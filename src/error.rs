//! Error types and Dolphin `CARD_RESULT_*` status codes.

use thiserror::Error;

/// Card is unlocked (`CARD_RESULT_UNLOCKED`).
pub const CARD_RESULT_UNLOCKED: i32 = 1;
/// Operation succeeded (`CARD_RESULT_READY`).
pub const CARD_RESULT_READY: i32 = 0;
/// Card is busy (`CARD_RESULT_BUSY`).
pub const CARD_RESULT_BUSY: i32 = -1;
/// Device in slot is not a memory card (`CARD_RESULT_WRONGDEVICE`).
pub const CARD_RESULT_WRONGDEVICE: i32 = -2;
/// No memory card inserted or card not mounted (`CARD_RESULT_NOCARD`).
pub const CARD_RESULT_NOCARD: i32 = -3;
/// File does not exist (`CARD_RESULT_NOFILE`).
pub const CARD_RESULT_NOFILE: i32 = -4;
/// Host I/O or card I/O failure (`CARD_RESULT_IOERROR`).
pub const CARD_RESULT_IOERROR: i32 = -5;
/// Card directory or file structure is corrupted (`CARD_RESULT_BROKEN`).
pub const CARD_RESULT_BROKEN: i32 = -6;
/// File already exists (`CARD_RESULT_EXIST`).
pub const CARD_RESULT_EXIST: i32 = -7;
/// No free directory entries remain (`CARD_RESULT_NOENT`).
pub const CARD_RESULT_NOENT: i32 = -8;
/// Insufficient free blocks on card (`CARD_RESULT_INSSPACE`).
pub const CARD_RESULT_INSSPACE: i32 = -9;
/// Operation not permitted (e.g. read-only or rollback mode) (`CARD_RESULT_NOPERM`).
pub const CARD_RESULT_NOPERM: i32 = -10;
/// Read/write offset or length exceeds file size (`CARD_RESULT_LIMIT`).
pub const CARD_RESULT_LIMIT: i32 = -11;
/// Filename exceeds 32 bytes (`CARD_RESULT_NAMETOOLONG`).
pub const CARD_RESULT_NAMETOOLONG: i32 = -12;
/// Card text encoding mismatch (`CARD_RESULT_ENCODING`).
pub const CARD_RESULT_ENCODING: i32 = -13;
/// Async operation was canceled (`CARD_RESULT_CANCELED`).
pub const CARD_RESULT_CANCELED: i32 = -14;
/// Invalid parameter or unrecoverable error (`CARD_RESULT_FATAL_ERROR`).
pub const CARD_RESULT_FATAL_ERROR: i32 = -128;

/// Convenience result alias for `gc-card` operations.
pub type CardResult<T> = Result<T, CardError>;

/// Error returned by GameCube memory card operations, mapping 1:1 to Dolphin
/// `CARD_RESULT_*` codes.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CardError {
    /// Card is busy (`CARD_RESULT_BUSY`, `-1`).
    #[error("memory card is busy")]
    Busy,
    /// Slot contains a non-card device (`CARD_RESULT_WRONGDEVICE`, `-2`).
    #[error("wrong device in memory card slot")]
    WrongDevice,
    /// No memory card is present or mounted (`CARD_RESULT_NOCARD`, `-3`).
    #[error("no memory card mounted")]
    NoCard,
    /// Requested save file does not exist (`CARD_RESULT_NOFILE`, `-4`).
    #[error("save file not found")]
    NoFile,
    /// Host filesystem or card I/O error (`CARD_RESULT_IOERROR`, `-5`).
    #[error("memory card I/O error: {0}")]
    IoError(String),
    /// Card directory or GCI image is corrupt or exceeds limits (`CARD_RESULT_BROKEN`, `-6`).
    #[error("memory card directory is broken: {0}")]
    Broken(String),
    /// Target save file already exists (`CARD_RESULT_EXIST`, `-7`).
    #[error("save file already exists")]
    Exist,
    /// No free directory slots remain (`CARD_RESULT_NOENT`, `-8`).
    #[error("no free directory entries available")]
    NoEnt,
    /// Insufficient free blocks on card (`CARD_RESULT_INSSPACE`, `-9`).
    #[error("insufficient free space on memory card")]
    InsSpace,
    /// Write or mutation not permitted (`CARD_RESULT_NOPERM`, `-10`).
    #[error("operation not permitted on memory card")]
    NoPerm,
    /// Offset or length exceeds the save file bounds (`CARD_RESULT_LIMIT`, `-11`).
    #[error("read/write exceeds save file bounds")]
    Limit,
    /// Save filename exceeds 32 bytes (`CARD_RESULT_NAMETOOLONG`, `-12`).
    #[error("save filename exceeds 32 bytes")]
    NameTooLong,
    /// Text encoding mismatch (`CARD_RESULT_ENCODING`, `-13`).
    #[error("memory card encoding mismatch")]
    Encoding,
    /// Operation was canceled (`CARD_RESULT_CANCELED`, `-14`).
    #[error("memory card operation canceled")]
    Canceled,
    /// Invalid argument or fatal error (`CARD_RESULT_FATAL_ERROR`, `-128`).
    #[error("fatal memory card error")]
    FatalError,
}

impl CardError {
    /// Creates a [`CardError::IoError`] with a descriptive message.
    pub fn io(detail: impl Into<String>) -> Self {
        Self::IoError(detail.into())
    }

    /// Creates a [`CardError::Broken`] with a descriptive message.
    pub fn broken(detail: impl Into<String>) -> Self {
        Self::Broken(detail.into())
    }

    /// Converts this error into its canonical Dolphin `CARD_RESULT_*` code.
    #[must_use]
    pub const fn result_code(&self) -> i32 {
        match self {
            Self::Busy => CARD_RESULT_BUSY,
            Self::WrongDevice => CARD_RESULT_WRONGDEVICE,
            Self::NoCard => CARD_RESULT_NOCARD,
            Self::NoFile => CARD_RESULT_NOFILE,
            Self::IoError(_) => CARD_RESULT_IOERROR,
            Self::Broken(_) => CARD_RESULT_BROKEN,
            Self::Exist => CARD_RESULT_EXIST,
            Self::NoEnt => CARD_RESULT_NOENT,
            Self::InsSpace => CARD_RESULT_INSSPACE,
            Self::NoPerm => CARD_RESULT_NOPERM,
            Self::Limit => CARD_RESULT_LIMIT,
            Self::NameTooLong => CARD_RESULT_NAMETOOLONG,
            Self::Encoding => CARD_RESULT_ENCODING,
            Self::Canceled => CARD_RESULT_CANCELED,
            Self::FatalError => CARD_RESULT_FATAL_ERROR,
        }
    }

    /// Converts a Dolphin `CARD_RESULT_*` integer code into `CardResult<()>`.
    ///
    /// Returns `Ok(())` for `CARD_RESULT_READY` (`0`) and `CARD_RESULT_UNLOCKED` (`1`).
    pub fn from_result_code(code: i32) -> CardResult<()> {
        match code {
            CARD_RESULT_READY | CARD_RESULT_UNLOCKED => Ok(()),
            CARD_RESULT_BUSY => Err(Self::Busy),
            CARD_RESULT_WRONGDEVICE => Err(Self::WrongDevice),
            CARD_RESULT_NOCARD => Err(Self::NoCard),
            CARD_RESULT_NOFILE => Err(Self::NoFile),
            CARD_RESULT_IOERROR => Err(Self::IoError("I/O error".into())),
            CARD_RESULT_BROKEN => Err(Self::Broken("card broken".into())),
            CARD_RESULT_EXIST => Err(Self::Exist),
            CARD_RESULT_NOENT => Err(Self::NoEnt),
            CARD_RESULT_INSSPACE => Err(Self::InsSpace),
            CARD_RESULT_NOPERM => Err(Self::NoPerm),
            CARD_RESULT_LIMIT => Err(Self::Limit),
            CARD_RESULT_NAMETOOLONG => Err(Self::NameTooLong),
            CARD_RESULT_ENCODING => Err(Self::Encoding),
            CARD_RESULT_CANCELED => Err(Self::Canceled),
            _ => Err(Self::FatalError),
        }
    }
}
