use thiserror::Error;

#[derive(Debug, Error)]
pub enum SoapError {
    #[error("ZIP Compression failed: {0}")]
    Zip(String),

    #[error("Network HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("XML parsing error: {0}")]
    Xml(String),

    #[error("SOAP Fault returned by DIAN: [{code}] {message}")]
    Fault { code: String, message: String },

    #[error("DIAN processing error: {0}")]
    Dian(String),

    #[error("Invalid DIAN SOAP response: {0}")]
    InvalidResponse(String),
}

impl From<SoapError> for core_domain::ports::DomainError {
    fn from(err: SoapError) -> Self {
        let message = err.to_string();
        if matches!(&err, SoapError::Zip(_)) {
            core_domain::ports::DomainError::internal_from(format!("Zip: {}", message), err)
        } else {
            core_domain::ports::DomainError::soap_from(message, err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion_preserves_the_typed_source() {
        let error: core_domain::ports::DomainError =
            SoapError::InvalidResponse("missing StatusCode".into()).into();
        let source = std::error::Error::source(&error).expect("typed source retained");
        assert!(source.downcast_ref::<SoapError>().is_some());
    }
}
