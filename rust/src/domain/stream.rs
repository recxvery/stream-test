use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::Serialize;

pub const MSG_LIVE: &str = "В эфире";
pub const MSG_INTERRUPTED: &str = "Стример скоро придёт";
pub const MSG_OFFLINE: &str = "Эфир завершён";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Live,
    Interrupted,
    Offline,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Interrupted => "interrupted",
            Self::Offline => "offline",
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Status {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "live" => Ok(Self::Live),
            "interrupted" => Ok(Self::Interrupted),
            "offline" => Ok(Self::Offline),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    pub key: String,
    pub status: Status,
    pub message: String,
    pub session_id: String,
    pub updated_at: DateTime<Utc>,
}

impl Stream {
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            status: Status::Offline,
            message: MSG_OFFLINE.to_string(),
            session_id: String::new(),
            updated_at: Utc::now(),
        }
    }

    pub fn set_live(&mut self) {
        self.status = Status::Live;
        self.message = MSG_LIVE.to_string();
        self.updated_at = Utc::now();
    }

    pub fn set_interrupted(&mut self) -> Result<(), DomainError> {
        if self.status != Status::Live {
            return Err(DomainError::InvalidTransition);
        }
        self.status = Status::Interrupted;
        self.message = MSG_INTERRUPTED.to_string();
        self.updated_at = Utc::now();
        Ok(())
    }

    pub fn set_offline(&mut self) {
        self.status = Status::Offline;
        self.message = MSG_OFFLINE.to_string();
        self.updated_at = Utc::now();
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DomainError {
    #[error("invalid status transition")]
    InvalidTransition,
    #[error("stream not found")]
    StreamNotFound,
    #[error("invalid stream")]
    InvalidStream,
}

pub trait StreamRepository: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<Stream>, DomainError>;
    fn save(&self, stream: &Stream) -> Result<(), DomainError>;
}
