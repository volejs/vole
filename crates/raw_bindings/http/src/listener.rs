use std::{
    io,
    net::{Shutdown, SocketAddr},
    pin::Pin,
    sync::{Arc, Mutex, Weak},
    task::{Context, Poll},
};

use axum::serve::Listener;
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
};

// The weak entries do not keep completed connections or their descriptors alive.
#[derive(Default)]
struct ConnectionState {
    forced: bool,
    sockets: Vec<Weak<std::net::TcpStream>>,
}

#[derive(Clone, Default)]
pub(crate) struct Connections(Arc<Mutex<ConnectionState>>);

impl Connections {
    pub(crate) fn shutdown(&self) {
        let mut connections = self.0.lock().unwrap();
        connections.forced = true;
        for socket in connections
            .sockets
            .drain(..)
            .filter_map(|entry| entry.upgrade())
        {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

pub(crate) struct TrackedListener {
    listener: TcpListener,
    connections: Connections,
}

impl TrackedListener {
    pub(crate) fn new(listener: TcpListener, connections: Connections) -> Self {
        Self {
            listener,
            connections,
        }
    }
}

pub(crate) struct TrackedStream {
    stream: TcpStream,
    _socket: Arc<std::net::TcpStream>,
}

impl Listener for TrackedListener {
    type Io = TrackedStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let (stream, addr) = Listener::accept(&mut self.listener).await;
            let result = (|| {
                let socket = stream.into_std()?;
                let duplicate = Arc::new(socket.try_clone()?);
                let stream = TcpStream::from_std(socket)?;
                Ok::<_, io::Error>((stream, duplicate))
            })();
            match result {
                Ok((stream, socket)) => {
                    let mut connections = self.connections.0.lock().unwrap();
                    if connections.forced {
                        let _ = socket.shutdown(Shutdown::Both);
                    } else {
                        connections
                            .sockets
                            .retain(|entry| entry.strong_count() != 0);
                        connections.sockets.push(Arc::downgrade(&socket));
                    }
                    return (
                        TrackedStream {
                            stream,
                            _socket: socket,
                        },
                        addr,
                    );
                }
                Err(error) => eprintln!("http connection setup error: {error}"),
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.listener.local_addr()
    }
}

impl AsyncRead for TrackedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for TrackedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
