use alloy_primitives::{FixedBytes, Signature};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EcdsaSignature(Signature);

impl From<Signature> for EcdsaSignature {
    fn from(signature: Signature) -> Self {
        Self(signature)
    }
}

impl From<EcdsaSignature> for Signature {
    fn from(signature: EcdsaSignature) -> Self {
        signature.0
    }
}

impl Serialize for EcdsaSignature {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        FixedBytes(self.0.as_bytes()).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for EcdsaSignature {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let FixedBytes(bytes) = FixedBytes::<65>::deserialize(deserializer)?;
        let signature = Signature::from_raw_array(&bytes).map_err(D::Error::custom)?;
        // `from_raw_array` also reads other forms of `v`, such as 0 and 1.
        if signature.as_bytes() != bytes {
            return Err(D::Error::custom("a signature's `v` must be 27 or 28"));
        }
        Ok(Self(signature))
    }
}
