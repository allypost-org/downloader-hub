use std::sync::Arc;

use app_config::common::{EndpointConfig, ProgramPathConfig, RequestConfig, TrashConfig};

#[derive(Debug, Clone)]
pub struct ActionCtx {
    pub endpoint: Arc<EndpointConfig>,
    pub dependency_paths: Arc<ProgramPathConfig>,
    pub request: Arc<RequestConfig>,
    pub trash: Arc<TrashConfig>,
}

impl ActionCtx {
    #[must_use]
    pub fn new(
        endpoint: EndpointConfig,
        dependency_paths: ProgramPathConfig,
        request: RequestConfig,
        trash: TrashConfig,
    ) -> Self {
        Self {
            endpoint: Arc::new(endpoint),
            dependency_paths: Arc::new(dependency_paths),
            request: Arc::new(request),
            trash: Arc::new(trash),
        }
    }
}
