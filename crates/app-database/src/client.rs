use std::collections::BTreeMap;

use app_config::common::DatabaseConfig;
use convex::{ConvexClient, ConvexClientBuilder, FunctionResult, WebSocketState};
use futures::StreamExt;
use tracing::{debug, instrument, trace};

use crate::error::{ConvexClientError, DatabaseError, ResponseError};

#[derive(derive_more::Debug)]
pub struct Database {
    #[debug(skip)]
    client: ConvexClient,
}

impl Database {
    #[instrument(name = "new_database_client", skip_all)]
    pub async fn new(cfg: DatabaseConfig) -> Result<Self, DatabaseError> {
        trace!(config = ?cfg, "Creating new database client");

        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let client = ConvexClientBuilder::new(&cfg.database_url)
            .with_on_state_change(tx)
            .build()
            .await
            .map_err(|e| DatabaseError::Init(ConvexClientError(e.into())))?;

        trace!("Database client created");

        let span = tracing::Span::current();
        tokio::task::spawn(async move {
            let _span = span.enter();
            debug!("Waiting for database to connect");
            while let Some(state) = rx.recv().await {
                match state {
                    WebSocketState::Connected => {
                        debug!("Database client connected");
                        break;
                    }
                    WebSocketState::Connecting => {
                        trace!(?state, "Database state changed");
                    }
                }
            }
        })
        .await
        .map_err(DatabaseError::FailedToConnect)?;

        Ok(Self { client })
    }

    pub async fn query<T>(
        &self,
        name: &str,
        args: BTreeMap<String, convex::Value>,
    ) -> Result<T, DatabaseError>
    where
        T: serde::de::DeserializeOwned,
    {
        let res = self
            .client
            .clone()
            .query(name, args)
            .await
            .map_err(|e| DatabaseError::Base(ConvexClientError(e.into())))?;

        Self::process_db_result(res).map_err(DatabaseError::Response)
    }

    pub async fn mutation<T>(
        &self,
        name: &str,
        args: BTreeMap<String, convex::Value>,
    ) -> Result<T, DatabaseError>
    where
        T: serde::de::DeserializeOwned,
    {
        let res = self
            .client
            .clone()
            .mutation(name, args)
            .await
            .map_err(|e| DatabaseError::Base(ConvexClientError(e.into())))?;

        Self::process_db_result(res).map_err(DatabaseError::Response)
    }

    pub async fn watch_query<T>(
        &self,
        name: &str,
        args: BTreeMap<String, convex::Value>,
    ) -> Result<impl futures::stream::Stream<Item = Result<T, ResponseError>> + use<T>, DatabaseError>
    where
        T: serde::de::DeserializeOwned,
    {
        self.client
            .clone()
            .subscribe(name, args)
            .await
            .map_err(|e| DatabaseError::Base(ConvexClientError(e.into())))
            .map(|x| x.map(Self::process_db_result))
    }
}

impl Database {
    pub fn process_db_result<T>(result: FunctionResult) -> Result<T, ResponseError>
    where
        T: serde::de::DeserializeOwned,
    {
        match result {
            FunctionResult::Value(v) => {
                let v = v.export();
                Ok(serde_json::from_value(v)?)
            }
            FunctionResult::ErrorMessage(e) => Err(ResponseError::Response(e)),
            FunctionResult::ConvexError(e) => Err(ResponseError::ConvexError(e)),
        }
    }
}
