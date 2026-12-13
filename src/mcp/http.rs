//! Loopback-only Streamable HTTP for local MCP clients.

use super::{catalog::invalid, ViscaServer};
use rmcp::transport::streamable_http_server::{
    session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
};
use std::future::Future;

impl ViscaServer {
    /// Serve Streamable HTTP on `/mcp` until `shutdown` completes.
    ///
    /// Accepts only a loopback listener. Non-browser local clients need no
    /// credentials. A browser Origin is refused. Use a host with its own
    /// authentication and transport policy for other deployments.
    /// Call [`Self::shutdown`] when all transports have stopped serving.
    pub async fn serve_http(
        &self,
        listener: tokio::net::TcpListener,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> crate::Result<()> {
        let addr = listener.local_addr()?;
        if !addr.ip().is_loopback() {
            return Err(invalid("MCP HTTP requires a loopback listener"));
        }
        let config = StreamableHttpServerConfig::default()
            .with_allowed_hosts([addr.ip().to_string(), "localhost".to_owned()])
            .enforce_origin_validation();
        let stop = config.cancellation_token.clone();
        let server = self.clone();
        let service = StreamableHttpService::<_, LocalSessionManager>::new(
            move || Ok(server.clone()),
            Default::default(),
            config,
        );
        let router = axum::Router::new().route_service("/mcp", service);
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                shutdown.await;
                stop.cancel();
            })
            .await?;
        Ok(())
    }
}
