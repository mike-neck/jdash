use std::fmt;
use std::str::FromStr;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MavenCoordinate {
    pub group_id: String,
    pub artifact_id: String,
    pub version: String,
}

#[derive(Error, Debug)]
pub enum CoordinateError {
    #[error("Invalid coordinate format. Expected 'groupId:artifactId:version', got '{0}'")]
    InvalidFormat(String),
}

impl FromStr for MavenCoordinate {
    type Err = CoordinateError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() != 3 {
            return Err(CoordinateError::InvalidFormat(s.to_string()));
        }

        Ok(MavenCoordinate {
            group_id: parts[0].to_string(),
            artifact_id: parts[1].to_string(),
            version: parts[2].to_string(),
        })
    }
}

impl fmt::Display for MavenCoordinate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.group_id, self.artifact_id, self.version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_valid_coordinate() {
        let coord: MavenCoordinate = "org.slf4j:slf4j-api:2.0.7".parse().unwrap();
        assert_eq!(coord.group_id, "org.slf4j");
        assert_eq!(coord.artifact_id, "slf4j-api");
        assert_eq!(coord.version, "2.0.7");
    }

    #[test]
    fn test_parse_invalid_coordinate() {
        let res: Result<MavenCoordinate, _> = "invalid-coord".parse();
        assert!(res.is_err());
    }
}
