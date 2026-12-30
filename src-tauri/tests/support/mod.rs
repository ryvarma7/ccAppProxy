#![allow(dead_code)]

use axum::Router;
use std::net::SocketAddr;
use tokio::task::JoinHandle;

/// Bind a mock upstream router on an ephemeral loopback port and serve it in
/// the background. Returns `(base_url, join_handle)`.
pub async fn spawn_mock(router: Router) -> (String, JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind mock");
    let addr: SocketAddr = listener.local_addr().expect("mock local_addr");
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (format!("http://{}", addr), handle)
}
