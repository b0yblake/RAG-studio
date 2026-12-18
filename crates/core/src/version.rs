use serde::{Deserialize, Serialize};

pub const PRODUCT_NAME: &str = "RAG Studio Hub";
pub const API_VERSION: &str = "v1";

/// Build information exposed by `GET /api/v1/version`.
///
/// Holds no configuration: no data root, bind address, account or host name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildInfo {
    pub product: String,
    pub version: String,
    pub api_version: String,
    pub build_profile: String,
}

impl BuildInfo {
    pub fn new(version: &str, build_profile: &str) -> Self {
        Self {
            product: PRODUCT_NAME.to_owned(),
            version: version.to_owned(),
            api_version: API_VERSION.to_owned(),
            build_profile: build_profile.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_info_serializes_only_public_fields() {
        let info = BuildInfo::new("1.2.3", "release");
        let json = serde_json::to_value(&info).expect("serialize");
        let keys: Vec<&str> = json
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["api_version", "build_profile", "product", "version"],
            "version payload must not grow configuration fields silently"
        );
        assert_eq!(json["version"], "1.2.3");
    }
}
