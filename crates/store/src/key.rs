use std::marker::PhantomData;

/// The path to a record `T`.
///
/// Encodes the key's name and ids into a unique path. Keys with different
/// names or ids produce different paths. IDs are not associative, so (`ab`, `c`)
/// and (`a`, `bc`) encode to different paths.
pub struct Key<T> {
    name: &'static str,
    ids: Vec<Vec<u8>>,
    record: PhantomData<fn() -> T>,
}

impl<T> Key<T> {
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            ids: Vec::new(),
            record: PhantomData,
        }
    }

    #[must_use]
    pub fn with(mut self, id: impl AsRef<[u8]>) -> Self {
        self.ids.push(id.as_ref().to_vec());
        self
    }

    pub fn path(&self) -> Vec<u8> {
        let segments =
            std::iter::once(self.name.as_bytes()).chain(self.ids.iter().map(Vec::as_slice));
        let mut path = Vec::new();
        for segment in segments {
            path.extend_from_slice(&(segment.len() as u32).to_le_bytes());
            path.extend_from_slice(segment);
        }
        path
    }
}

#[cfg(test)]
mod tests {
    use super::Key;

    #[test]
    fn path_encoding_is_unique() {
        let first: Key<()> = Key::new("ab").with("c");
        let second: Key<()> = Key::new("a").with("bc");
        assert_ne!(first.path(), second.path());
    }

    #[test]
    fn path_encoding_includes_empty_id() {
        let bare: Key<()> = Key::new("vaults");
        let empty_id: Key<()> = Key::new("vaults").with([]);
        assert_ne!(bare.path(), empty_id.path());
    }
}
