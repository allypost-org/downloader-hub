use std::{path::PathBuf, sync::Arc};

use app_peer_comms::PeeringEndpoint;

pub mod impls;

pub trait Downloadable {
    type Error;

    #[expect(dead_code)]
    fn suggested_name(&self) -> Option<Arc<str>> {
        None
    }

    async fn download_into(
        &self,
        peering: &PeeringEndpoint,
        to: tokio::fs::File,
    ) -> Result<Option<PathBuf>, Self::Error>;
}
