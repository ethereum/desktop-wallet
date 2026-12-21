use edw_network::{bundler_config::default_bundler_urls, http::parse_http_url};
use edw_store::WriteTx;
use reqwest::Url;

use super::{Instance, InstanceError, keys};

impl Instance {
    /// Bundler URLs in fallback order. Seeds the chain's default the first time the record is
    /// missing.
    pub async fn bundler_urls(&self) -> Result<Vec<Url>, InstanceError> {
        let mut tx = self.store.begin_write().await?;
        let urls = self.stored_bundler_urls(&mut tx).await?;
        tx.commit().await?;
        parse_urls(urls)
    }

    /// Appends a fallback URL.
    pub async fn add_bundler_url(&self, url: &str) -> Result<Vec<Url>, InstanceError> {
        let url = normalize_url(url)?;
        let mut tx = self.store.begin_write().await?;
        let mut urls = self.stored_bundler_urls(&mut tx).await?;
        if urls.iter().any(|existing| existing == &url) {
            return Err(InstanceError::DuplicateBundlerUrl(url));
        }
        urls.push(url);
        tx.set(&keys::BUNDLER_CONFIG, &urls)?;
        tx.commit().await?;
        parse_urls(urls)
    }

    /// Drops one URL. The last remaining URL cannot be removed.
    pub async fn remove_bundler_url(&self, url: &str) -> Result<Vec<Url>, InstanceError> {
        let url = normalize_url(url)?;
        let mut tx = self.store.begin_write().await?;
        let mut urls = self.stored_bundler_urls(&mut tx).await?;
        let Some(index) = urls.iter().position(|existing| existing == &url) else {
            return Err(InstanceError::UnknownBundlerUrl(url));
        };
        if urls.len() == 1 {
            return Err(InstanceError::LastBundlerUrl);
        }
        urls.remove(index);
        tx.set(&keys::BUNDLER_CONFIG, &urls)?;
        tx.commit().await?;
        parse_urls(urls)
    }

    /// The chain's default bundler list, when none is stored yet.
    pub(super) async fn install_default_bundler_config(&self) -> Result<(), InstanceError> {
        let mut tx = self.store.begin_write().await?;
        self.stored_bundler_urls(&mut tx).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn stored_bundler_urls(
        &self,
        tx: &mut WriteTx<'_>,
    ) -> Result<Vec<String>, InstanceError> {
        if let Some(urls) = tx.get(&keys::BUNDLER_CONFIG).await? {
            return Ok(urls);
        }
        let urls = default_bundler_urls(self.network.id);
        tx.set(&keys::BUNDLER_CONFIG, &urls)?;
        Ok(urls)
    }
}

fn parse_urls(urls: Vec<String>) -> Result<Vec<Url>, InstanceError> {
    urls.into_iter()
        .map(|url| Ok(parse_http_url(&url)?))
        .collect()
}

fn normalize_url(url: &str) -> Result<String, InstanceError> {
    let trimmed = url.trim();
    parse_http_url(trimmed)?;
    Ok(trimmed.to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use edw_primitives::NetworkId;

    use super::super::Instance;
    use crate::instance::InstanceError;

    #[tokio::test]
    async fn a_missing_bundler_record_seeds_pimlico_on_mainnet() {
        let instance = Instance::in_memory(NetworkId(1)).await;
        let urls = instance.bundler_urls().await.unwrap();
        assert_eq!(urls.len(), 1);
        assert_eq!(urls[0].as_str(), "https://public.pimlico.io/v2/1/rpc");
    }

    #[tokio::test]
    async fn the_last_bundler_url_cannot_be_removed() {
        let instance = Instance::in_memory(NetworkId(1)).await;
        let err = instance
            .remove_bundler_url("https://public.pimlico.io/v2/1/rpc")
            .await
            .unwrap_err();
        assert!(matches!(err, InstanceError::LastBundlerUrl));
        instance
            .add_bundler_url("https://bundler.example/rpc")
            .await
            .unwrap();
        let left = instance
            .remove_bundler_url("https://public.pimlico.io/v2/1/rpc")
            .await
            .unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].as_str(), "https://bundler.example/rpc");
    }

    #[tokio::test]
    async fn a_local_instance_starts_with_no_bundler() {
        let instance = Instance::in_memory(NetworkId(31_337)).await;
        instance.install_default_bundler_config().await.unwrap();
        assert!(instance.bundler_urls().await.unwrap().is_empty());
    }
}
