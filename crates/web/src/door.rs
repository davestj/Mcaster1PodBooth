// SPDX-License-Identifier: GPL-3.0-or-later
//! One port for HTTP and HTTPS. The first byte tells which one a visitor speaks.

use std::io::{Error, Result};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use rustls::ServerConfig;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

/// Visitors at the same time.
const MOST: usize = 200;
const PATIENCE: Duration = Duration::from_secs(10);
/// How a TLS connection begins.
const HELLO: u8 = 0x16;

#[derive(Debug, Clone, Copy)]
pub struct Visitor {
    pub address: SocketAddr,
    pub encrypted: bool,
}

enum Wire {
    Plain(TcpStream),
    Encrypted(Box<TlsStream<TcpStream>>),
}

pub struct Line {
    wire: Wire,
    _place: OwnedSemaphorePermit,
}

pub struct Door {
    visitors: mpsc::Receiver<(Line, Visitor)>,
    here: SocketAddr,
}

impl Door {
    pub fn open(listener: TcpListener, tls: Arc<ServerConfig>) -> Self {
        let here = listener.local_addr().unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 0)));
        let (tx, visitors) = mpsc::channel(16);
        let (places, tls) = (Arc::new(Semaphore::new(MOST)), TlsAcceptor::from(tls));
        tokio::spawn(async move {
            while let Ok(place) = places.clone().acquire_owned().await {
                let Ok((stream, address)) = listener.accept().await else {
                    // Too many open files, for example.
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                };
                let (tx, tls) = (tx.clone(), tls.clone());
                // Each on its own, so that a slow one holds up nobody.
                tokio::spawn(async move {
                    if let Ok(Ok((wire, encrypted))) = timeout(PATIENCE, greet(stream, tls)).await {
                        let _ = tx.send((Line { wire, _place: place }, Visitor { address, encrypted })).await;
                    }
                });
            }
        });
        Self { visitors, here }
    }
}

async fn greet(stream: TcpStream, tls: TlsAcceptor) -> Result<(Wire, bool)> {
    let _ = stream.set_nodelay(true);
    let mut first = [0];
    if stream.peek(&mut first).await? == 0 {
        return Err(Error::other("gone"));
    }
    if first[0] == HELLO {
        Ok((Wire::Encrypted(Box::new(tls.accept(stream).await?)), true))
    } else {
        Ok((Wire::Plain(stream), false))
    }
}

impl Listener for Door {
    type Io = Line;
    type Addr = Visitor;

    async fn accept(&mut self) -> (Line, Visitor) {
        match self.visitors.recv().await {
            Some(visitor) => visitor,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> Result<Visitor> {
        Ok(Visitor { address: self.here, encrypted: false })
    }
}

impl Connected<IncomingStream<'_, Door>> for Visitor {
    fn connect_info(stream: IncomingStream<'_, Door>) -> Self {
        *stream.remote_addr()
    }
}

impl AsyncRead for Line {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<Result<()>> {
        match &mut self.wire {
            Wire::Plain(s) => Pin::new(s).poll_read(cx, buf),
            Wire::Encrypted(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Line {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<Result<usize>> {
        match &mut self.wire {
            Wire::Plain(s) => Pin::new(s).poll_write(cx, buf),
            Wire::Encrypted(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<()>> {
        match &mut self.wire {
            Wire::Plain(s) => Pin::new(s).poll_flush(cx),
            Wire::Encrypted(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<()>> {
        match &mut self.wire {
            Wire::Plain(s) => Pin::new(s).poll_shutdown(cx),
            Wire::Encrypted(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}
