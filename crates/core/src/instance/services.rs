use reqwest::Url;

use super::{Instance, InstanceError};
use crate::network::{bundler_config::default_bundler_urls, db::NetworkDb, http::parse_http_url};

impl Instance {
    /// Bundler URLs in fallback order. Seeds the chain's default the first time the record is
    /// missing.
    pub async fn bundler_urls(&self) -> Result<Vec<Url>, InstanceError> {
        self.stored_bundler_urls()
            .await?
            .into_iter()
            .map(|url| Ok(parse_http_url(&url)?))
            .collect()
    }

    /// Appends a fallback URL.
    pub async fn add_bundler_url(&self, url: &str) -> Result<Vec<Url>, InstanceError> {
        let url = normalize_url(url)?;
        let mut urls = self.stored_bundler_urls().await?;
        if urls.iter().any(|existing| existing == &url) {
            return Err(InstanceError::DuplicateBundlerUrl(url));
        }
        urls.push(url);
        self.network_db().put_bundler_config(&urls).await?;
        self.bundler_urls().await
    }

    /// Drops one URL. The last remaining URL cannot be removed.
    pub async fn remove_bundler_url(&self, url: &str) -> Result<Vec<Url>, InstanceError> {
        let url = normalize_url(url)?;
        let mut urls = self.stored_bundler_urls().await?;
        let Some(index) = urls.iter().position(|existing| existing == &url) else {
            return Err(InstanceError::UnknownBundlerUrl(url));
        };
        if urls.len() == 1 {
            return Err(InstanceError::LastBundlerUrl);
        }
        urls.remove(index);
        self.network_db().put_bundler_config(&urls).await?;
        self.bundler_urls().await
    }

    /// The chain's default bundler list, when none is stored yet.
    pub(super) async fn install_default_bundler_config(&self) -> Result<(), InstanceError> {
        if self.network_db().get_bundler_config().await?.is_some() {
            return Ok(());
        }
        let urls = default_bundler_urls(self.network.id);
        self.network_db().put_bundler_config(&urls).await?;
        Ok(())
    }

    async fn stored_bundler_urls(&self) -> Result<Vec<String>, InstanceError> {
        let records = self.network_db();
        if let Some(urls) = records.get_bundler_config().await? {
            return Ok(urls);
        }
        let urls = default_bundler_urls(self.network.id);
        records.put_bundler_config(&urls).await?;
        Ok(urls)
    }
}

fn normalize_url(url: &str) -> Result<String, InstanceError> {
    let trimmed = url.trim();
    parse_http_url(trimmed)?;
    Ok(trimmed.to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::Instance;
    use crate::{instance::InstanceError, network::NetworkId};

    #[tokio::test]
    async fn a_missing_bundler_record_seeds_pimlico_on_mainnet() {
        let instance = Instance::in_memory(NetworkId(1));
        let urls = instance.bundler_urls().await.unwrap();
        assert_eq!(urls.len(), 1);
        assert_eq!(urls[0].as_str(), "https://public.pimlico.io/v2/1/rpc");
    }

    #[tokio::test]
    async fn the_last_bundler_url_cannot_be_removed() {
        let instance = Instance::in_memory(NetworkId(1));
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
        let instance = Instance::in_memory(NetworkId(31_337));
        instance.install_default_bundler_config().await.unwrap();
        assert!(instance.bundler_urls().await.unwrap().is_empty());
    }
}
