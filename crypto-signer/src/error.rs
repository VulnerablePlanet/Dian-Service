use thiserror::Error;

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("Canonicalization failed: {0}")]
    C14n(String),

    #[error("Vault error: {0}")]
    Vault(String),

    #[error("Provider error: {0}")]
    Provider(String),

    #[error("Signing failed: {0}")]
    Signing(String),

    #[error("XML parsing/formatting error: {0}")]
    Xml(String),

    #[error("Serialization/Deserialization failed: {0}")]
    Serde(#[from] serde_json::Error),
}

impl From<CryptoError> for core_domain::ports::DomainError {
    fn from(err: CryptoError) -> Self {
        let message = err.to_string();
        if matches!(&err, CryptoError::Serde(_)) {
            core_domain::ports::DomainError::internal_from(format!("Serde: {}", message), err)
        } else {
            core_domain::ports::DomainError::crypto_from(message, err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion_preserves_the_typed_source() {
        let error: core_domain::ports::DomainError = CryptoError::Provider("offline".into()).into();
        let source = std::error::Error::source(&error).expect("typed source retained");
        assert!(source.downcast_ref::<CryptoError>().is_some());
    }
}
