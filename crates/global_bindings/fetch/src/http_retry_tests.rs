use std::{convert::Infallible, time::Duration};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::{Method, Request, StatusCode};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
    time::timeout,
};

use super::{is_premature_response_close, request_with_retry};

const WAIT: Duration = Duration::from_secs(5);

// Read each request before dropping its socket. This is a real early EOF after
// transmission, not Hyper's existing retry for an unstarted request.
async fn fixture(responses: Vec<&'static [u8]>) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        for response in responses {
            let (mut socket, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
            let mut request = Vec::new();
            loop {
                let mut chunk = [0; 1024];
                let read = timeout(WAIT, socket.read(&mut chunk)).await.unwrap().unwrap();
                assert_ne!(read, 0, "client closed without sending a request");
                request.extend_from_slice(&chunk[..read]);
                if request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                    break;
                }
            }
            socket.write_all(response).await.unwrap();
            socket.shutdown().await.unwrap();
        }
    });
    (url, task)
}

fn request(method: Method, url: String, body: &'static [u8]) -> Request<BoxBody<Bytes, Infallible>> {
    Request::builder()
        .method(method)
        .uri(url)
        .body(Full::new(Bytes::from_static(body)).boxed())
        .unwrap()
}

#[tokio::test]
async fn retries_empty_get_and_head_after_early_eof() {
    for method in [Method::GET, Method::HEAD] {
        let (url, task) = fixture(vec![
            b"",
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ])
        .await;
        let client = crate::http::build_client(None).unwrap();
        let response = timeout(WAIT, request_with_retry(&client, request(method, url, b"")))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        timeout(WAIT, task).await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn does_not_retry_post_or_requests_with_a_body() {
    for (method, body) in [(Method::POST, b"".as_slice()), (Method::GET, b"payload".as_slice())] {
        let (url, task) = fixture(vec![b""]).await;
        let client = crate::http::build_client(None).unwrap();
        let error = timeout(WAIT, request_with_retry(&client, request(method, url, body)))
            .await
            .unwrap()
            .unwrap_err();
        // Retrying would hit the now-closed listener and yield a connect error.
        assert!(!error.is_connect(), "request was replayed after being transmitted");
        timeout(WAIT, task).await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn does_not_retry_a_failed_retry() {
    let (url, task) = fixture(vec![b"", b""]).await;
    let client = crate::http::build_client(None).unwrap();
    let error = timeout(WAIT, request_with_retry(&client, request(Method::GET, url, b"")))
        .await
        .unwrap()
        .unwrap_err();
    assert!(is_premature_response_close(&error));
    timeout(WAIT, task).await.unwrap().unwrap();
}

#[tokio::test]
async fn does_not_retry_invalid_headers_or_a_truncated_response_body() {
    let (url, task) = fixture(vec![b"HTTP/1.1 200 OK\r\ninvalid header\r\n\r\n"]).await;
    let client = crate::http::build_client(None).unwrap();
    let error = timeout(WAIT, request_with_retry(&client, request(Method::GET, url, b"")))
        .await
        .unwrap()
        .unwrap_err();
    assert!(!error.is_connect());
    assert!(!is_premature_response_close(&error));
    timeout(WAIT, task).await.unwrap().unwrap();

    let (url, task) = fixture(vec![
        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nx",
    ])
    .await;
    let response = timeout(WAIT, request_with_retry(&client, request(Method::GET, url, b"")))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(timeout(WAIT, response.into_body().collect()).await.unwrap().is_err());
    timeout(WAIT, task).await.unwrap().unwrap();
}
