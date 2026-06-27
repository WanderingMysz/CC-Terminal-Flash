use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("SWF parse error: {0}")]
    SwfParse(String),

    #[error("Render error: {0}")]
    Render(String),
}
