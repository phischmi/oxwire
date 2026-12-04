//! Extension point for digest generation inside oxwire.
//!
//! In V1 digests are written by an external assistant via MCP. A later
//! fallback (e.g. Gemini when scheduled runs fail) implements
//! [`DigestProvider`] and is driven by [`run_provider`], which uses exactly
//! the same batch/ack logic as the MCP tools.

use anyhow::Result;

use super::{AckOutcome, DigestService, PendingArticle, doc::DigestInput};
use crate::db::topics::Topic;

pub trait DigestProvider: Send + Sync {
    /// Short identifier stored in `digests.source`, e.g. `internal:gemini`.
    fn name(&self) -> &str;

    /// Produce the structured digest for the given articles.
    fn generate(
        &self,
        topics: &[Topic],
        articles: &[PendingArticle],
    ) -> impl std::future::Future<Output = Result<DigestInput>> + Send;
}

/// Run one digest cycle with an internal provider. Returns `None` if nothing
/// was pending. If generation fails, the batch is simply not acknowledged.
pub async fn run_provider<P: DigestProvider>(
    service: &DigestService,
    provider: &P,
) -> Result<Option<AckOutcome>> {
    let batch = service.create_batch(None).await?;
    let Some(batch_id) = batch.batch_id else {
        return Ok(None);
    };
    let topics = crate::db::topics::list(service.db()).await?;
    let digest = provider.generate(&topics, &batch.articles).await?;
    let outcome = service
        .ack_batch(&batch_id, Some(&digest), provider.name())
        .await?;
    Ok(Some(outcome))
}
