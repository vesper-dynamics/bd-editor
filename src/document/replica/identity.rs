//! Ordinary batches share tokens by pointer. Assign a stable nonce only on export.
use std::sync::Arc;
#[cfg(feature = "persistence")]
use std::sync::OnceLock;

#[derive(Default, Clone)]
pub(super) struct Token(
    #[cfg(feature = "persistence")] Arc<OnceLock<[u8; 16]>>,
    #[cfg(not(feature = "persistence"))] Arc<()>,
);

impl PartialEq for Token {
    fn eq(&self, other: &Self) -> bool {
        if Arc::ptr_eq(&self.0, &other.0) {
            return true;
        }
        #[cfg(feature = "persistence")]
        if let Some(id) = self.0.get() {
            return other.0.get() == Some(id);
        }
        false
    }
}
impl Eq for Token {}

#[cfg(feature = "persistence")]
impl serde::Serialize for Token {
    fn serialize<S: serde::Serializer>(&self, out: S) -> Result<S::Ok, S::Error> {
        if self.0.get().is_none() {
            let mut id = [0; 16];
            getrandom::fill(&mut id).map_err(serde::ser::Error::custom)?;
            // Concurrent checkpoints must publish the same winning value.
            let _ = self.0.set(id);
        }
        self.0
            .get()
            .ok_or_else(|| serde::ser::Error::custom("missing identity"))?
            .serialize(out)
    }
}
#[cfg(feature = "persistence")]
impl<'de> serde::Deserialize<'de> for Token {
    fn deserialize<D: serde::Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        let nonce = <[u8; 16]>::deserialize(source)?;
        Ok(Self(Arc::new(OnceLock::from(nonce))))
    }
}
