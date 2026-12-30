use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AppError {
    Config(String),
    Io(String),
    Secret(String),
    Proxy(String),
    Upstream(String),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppError::Config(msg) => write!(f, "config error: {msg}"),
            AppError::Io(msg) => write!(f, "io error: {msg}"),
            AppError::Secret(msg) => write!(f, "secret error: {msg}"),
            AppError::Proxy(msg) => write!(f, "proxy error: {msg}"),
            AppError::Upstream(msg) => write!(f, "upstream error: {msg}"),
        }
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        AppError::Io(err.to_string())
    }
}
