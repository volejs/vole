use axum::{
    Router,
    body::Bytes,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response as AxumResponse},
    routing::any,
};
use rquickjs::{
    Array, Ctx, Function, Object, Promise, Result, TypedArray, Value,
    module::{Declarations, Exports, ModuleDef},
};
use std::collections::HashMap;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::{mpsc, oneshot, watch};

mod listener;
use listener::{Connections, TrackedListener};

static SERVERS: OnceLock<Mutex<HashMap<u64, ServerHandle>>> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
struct ServerHandle {
    shutdown: mpsc::Sender<()>,
    stopped: watch::Receiver<bool>,
}

fn servers() -> &'static Mutex<HashMap<u64, ServerHandle>> {
    SERVERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::SeqCst)
}

#[derive(Debug)]
struct HttpRequest {
    method: String,
    uri: String,
    headers: Vec<Vec<String>>,
    body: Vec<u8>,
    response_tx: oneshot::Sender<HttpResponse>,
}

#[derive(Debug, Clone)]
struct HttpResponse {
    status: u16,
    headers: Vec<Vec<String>>,
    body: Vec<u8>,
}

fn http_serve<'js>(
    ctx: Ctx<'js>,
    hostname: String,
    port: u16,
    dispatcher: Function<'js>,
    shutdown_timeout_ms: u32,
) -> Result<Promise<'js>> {
    let (promise, resolve, reject) = ctx.promise()?;
    let ctx_clone = ctx.clone();

    let addr: std::net::SocketAddr = match format!("{}:{}", hostname, port).parse() {
        Ok(a) => a,
        Err(_) => {
            return Err(rquickjs::Error::Exception);
        }
    };

    ctx.spawn(async move {
        let (req_tx, mut req_rx) = mpsc::channel::<HttpRequest>(32);
        let (shutdown_tx, mut shutdown_rx) = mpsc::channel::<()>(1);
        let (stopped_tx, stopped_rx) = watch::channel(false);

        let server_id = next_id();
        // Start the axum server in a dedicated tokio task.
        let listener = match tokio::net::TcpListener::bind(&addr).await {
            Ok(l) => l,
            Err(e) => {
                eprintln!("http server bind error: {}", e);
                let _ = reject.call::<_, ()>((e.to_string(),));
                return;
            }
        };

        let bound_port = match listener.local_addr() {
            Ok(address) => address.port(),
            Err(error) => {
                let _ = reject.call::<_, ()>((error.to_string(),));
                return;
            }
        };
        servers().lock().unwrap().insert(
            server_id,
            ServerHandle {
                shutdown: shutdown_tx,
                stopped: stopped_rx,
            },
        );
        let (axum_shutdown_tx, axum_shutdown_rx) = oneshot::channel();
        let mut axum_shutdown_tx = Some(axum_shutdown_tx);
        let connections = Connections::default();
        let listener = TrackedListener::new(listener, connections.clone());
        let mut axum_handle = tokio::spawn(run_axum_server(listener, req_tx, axum_shutdown_rx));
        let mut active: Option<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'js>>> = None;
        let mut deadline: Option<std::pin::Pin<Box<tokio::time::Sleep>>> = None;
        let mut forced = false;

        // Resolve the promise immediately with the server id.
        let result = Object::new(ctx_clone.clone()).unwrap();
        let _ = result.set("_id", server_id);
        let _ = result.set("port", bound_port);
        let _ = resolve.call::<_, ()>((result,));

        // Process incoming HTTP requests by delegating to the JS handler.
        loop {
            tokio::select! {
                Some(req) = req_rx.recv(), if active.is_none() && !forced => {
                    let ctx = ctx_clone.clone();
                    let dispatcher = dispatcher.clone();
                    active = Some(Box::pin(async move {
                        let resp = handle_request(ctx, &dispatcher, req.method, req.uri, req.headers, req.body).await;
                        let _ = req.response_tx.send(resp);
                    }));
                }
                _ = async { active.as_mut().unwrap().await }, if active.is_some() => {
                    active = None;
                }
                _ = shutdown_rx.recv(), if axum_shutdown_tx.is_some() => {
                    if let Some(shutdown) = axum_shutdown_tx.take() {
                        let _ = shutdown.send(());
                    }
                    deadline = Some(Box::pin(tokio::time::sleep(std::time::Duration::from_millis(shutdown_timeout_ms.into()))));
                }
                _ = async { deadline.as_mut().unwrap().await }, if deadline.is_some() => {
                    deadline = None;
                    forced = true;
                    active = None;
                    req_rx.close();
                    while req_rx.try_recv().is_ok() {}
                    connections.shutdown();
                }
                result = &mut axum_handle => {
                    if let Err(error) = result {
                        eprintln!("http server task error: {}", error);
                    }
                    break;
                }
            }
        }

        // Axum has stopped accepting and joined its connection tasks. Keep the
        // dispatcher available until then so accepted requests can still finish.
        drop(req_rx);
        drop(dispatcher);
        servers().lock().unwrap().remove(&server_id);
        let _ = stopped_tx.send(true);
    });

    Ok(promise)
}

fn http_server_shutdown<'js>(ctx: Ctx<'js>, id: u64) -> Result<Promise<'js>> {
    let (promise, resolve, _reject) = ctx.promise()?;

    let handle = servers().lock().unwrap().get(&id).cloned();
    ctx.spawn(async move {
        if let Some(mut handle) = handle {
            // A full channel already contains a shutdown request. All callers
            // wait for the same completion signal instead of queueing work.
            let _ = handle.shutdown.try_send(());
            let _ = handle.stopped.wait_for(|stopped| *stopped).await;
        }
        let _ = resolve.call::<_, ()>(((),));
    });

    Ok(promise)
}

async fn run_axum_server(
    listener: TrackedListener,
    req_tx: mpsc::Sender<HttpRequest>,
    shutdown: oneshot::Receiver<()>,
) {
    let root_req_tx = req_tx.clone();
    let app = Router::new()
        .route(
            "/",
            any(
                move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
                    forward_axum_request(root_req_tx.clone(), method, uri, headers, body)
                },
            ),
        )
        .route(
            "/{*path}",
            any(
                move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
                    forward_axum_request(req_tx.clone(), method, uri, headers, body)
                },
            ),
        );

    let _ = axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = shutdown.await;
        })
        .await;
}

fn forward_axum_request(
    req_tx: mpsc::Sender<HttpRequest>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = AxumResponse> + Send>> {
    Box::pin(async move {
        let headers_vec: Vec<Vec<String>> = headers
            .iter()
            .map(|(k, v)| vec![k.as_str().to_string(), v.to_str().unwrap_or("").to_string()])
            .collect();

        let (response_tx, response_rx) = oneshot::channel::<HttpResponse>();
        let req = HttpRequest {
            method: method.as_str().to_string(),
            uri: uri.to_string(),
            headers: headers_vec,
            body: body.to_vec(),
            response_tx,
        };

        if req_tx.send(req).await.is_err() {
            return (StatusCode::SERVICE_UNAVAILABLE, "server shutting down").into_response();
        }

        match response_rx.await {
            Ok(resp) => {
                let mut axum_resp = AxumResponse::builder().status(resp.status);
                for pair in resp.headers {
                    if pair.len() >= 2 {
                        axum_resp = axum_resp.header(&pair[0], &pair[1]);
                    }
                }
                axum_resp
                    .body(axum::body::Body::from(resp.body))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
            }
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    })
}

async fn handle_request<'js>(
    ctx: Ctx<'js>,
    dispatcher: &Function<'js>,
    method: String,
    uri: String,
    headers: Vec<Vec<String>>,
    body: Vec<u8>,
) -> HttpResponse {
    let result = (async || -> Result<HttpResponse> {
        let headers_arr = Array::new(ctx.clone())?;
        for (i, pair) in headers.iter().enumerate() {
            let arr = Array::new(ctx.clone())?;
            for (j, s) in pair.iter().enumerate() {
                arr.set(j, s.as_str())?;
            }
            headers_arr.set(i, arr)?;
        }

        let body_ta = TypedArray::new_copy(ctx.clone(), &body)?;

        let result: Value =
            dispatcher.call((method.as_str(), uri.as_str(), headers_arr, body_ta))?;

        let result = if result.is_promise() {
            let promise: Promise = result.into_promise().ok_or(rquickjs::Error::Exception)?;
            promise.into_future::<Value>().await?
        } else {
            result
        };

        let obj = result.into_object().ok_or(rquickjs::Error::Exception)?;
        let status: u16 = obj.get("status")?;
        let headers: Vec<Vec<String>> = obj.get("headers")?;
        let body_ta: TypedArray<u8> = obj.get("body")?;
        let body = if let Some(raw) = body_ta.as_raw() {
            // Safety: copy/use the bytes synchronously before JS can run again.
            unsafe { std::slice::from_raw_parts(raw.cast::<u8>().as_ptr(), raw.len()) }.to_vec()
        } else {
            Vec::new()
        };

        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    })()
    .await;

    match result {
        Ok(resp) => resp,
        Err(e) => {
            if matches!(e, rquickjs::Error::Exception) {
                // The error is handled as an HTTP 500, not left pending on the
                // shared JS context where it could affect the next request.
                let _ = ctx.catch();
            }
            eprintln!("http handler error: {:?}", e);
            HttpResponse {
                status: 500,
                headers: Vec::new(),
                body: b"Internal Server Error".to_vec(),
            }
        }
    }
}

/// Native module exposing the low-level HTTP server operations used by the `vole:http` JS shim.
pub struct HttpRawModule;

impl ModuleDef for HttpRawModule {
    fn declare<'js>(decl: &Declarations<'js>) -> Result<()> {
        decl.declare("__std_http_serve")?;
        decl.declare("__std_http_server_shutdown")?;
        Ok(())
    }

    fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> Result<()> {
        exports.export("__std_http_serve", Function::new(ctx.clone(), http_serve))?;
        exports.export(
            "__std_http_server_shutdown",
            Function::new(ctx.clone(), http_server_shutdown),
        )?;
        Ok(())
    }
}

