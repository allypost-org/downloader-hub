use std::ops::Deref;

use super::{AuthResult, AuthedInfo, CentralProtocol, RPC_ALPN, request};
use crate::{IrohEndpointAddr, PeeringEndpoint};

pub struct AuthenticatedClient(irpc::Client<CentralProtocol>);

#[derive(Debug, thiserror::Error)]
pub enum AuthenticateError {
    #[error("central rejected the API key")]
    Unauthorized,
    #[error("connecting to central failed")]
    Connect(#[from] iroh::endpoint::ConnectError),
    #[error(transparent)]
    Transport(#[from] irpc::Error),
}

impl AuthenticatedClient {
    pub async fn connect(
        peering: &PeeringEndpoint,
        central_addr: IrohEndpointAddr,
        auth: request::Auth,
    ) -> Result<(Self, AuthedInfo), AuthenticateError> {
        let connection = peering
            .router
            .endpoint()
            .connect(central_addr, RPC_ALPN)
            .await?;
        // Auth applies to this QUIC connection, so reconnecting must authenticate again.
        let client = irpc::Client::boxed(irpc_iroh::IrohRemoteConnection::new(connection));
        match client.rpc(auth).await? {
            AuthResult::Ok(info) => Ok((Self(client), info)),
            AuthResult::Unauthorized => Err(AuthenticateError::Unauthorized),
        }
    }
}

impl Deref for AuthenticatedClient {
    type Target = irpc::Client<CentralProtocol>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
