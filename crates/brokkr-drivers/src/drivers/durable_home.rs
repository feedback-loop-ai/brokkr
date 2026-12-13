//! The keyed address and protected directory walk for durable harness homes.

use std::{
    ffi::OsStr,
    fs::File,
    io,
    os::fd::{AsFd, OwnedFd},
    path::{Path, PathBuf},
};

use brokkr_core::seat::is_clean_transcript_path;
use brokkr_hands::hands::{private_dir, unchanged, Anchor, Existing, Keyed, SEAT_SCRATCH};
use brokkr_hands::protected::Unprotected;
use rustix::fs::{openat, Mode, OFlags};
use thiserror::Error;

#[derive(Debug, Error)]
pub(crate) enum HomeError {
    #[error("the kept session home differs from its keyed address")]
    Address,
    #[error(transparent)]
    Protected(#[from] Unprotected),
}

#[derive(Debug, Error)]
pub(crate) enum StoreOpenError {
    #[error("the retained store is outside the site's kept session home")]
    Address,
    #[error("could not reopen the kept store: {}", .0.kind())]
    Io(#[from] io::Error),
}

/// The site's stable home inside its owning attempt's keyed scratch tree.
pub(crate) struct DurableHome {
    anchor: Anchor,
    site: PathBuf,
}

impl DurableHome {
    pub(crate) fn open(home: &Path) -> Result<Self, HomeError> {
        let attempt = home.parent().ok_or(HomeError::Address)?;
        let scratch = attempt.parent().ok_or(HomeError::Address)?;
        let keyed = Keyed::of_scratch(scratch).ok_or(HomeError::Address)?;
        let id = attempt
            .file_name()
            .filter(|name| attempt_name(name))
            .ok_or(HomeError::Address)?;
        let name = home
            .file_name()
            .filter(|name| seat_name(name))
            .ok_or(HomeError::Address)?;
        let site = Path::new(SEAT_SCRATCH).join(id).join(name);
        if home.as_os_str() != keyed.path().join(&site).as_os_str() {
            return Err(HomeError::Address);
        }
        let anchor = keyed.anchor()?;
        Ok(Self { anchor, site })
    }

    /// Keep a driver's address error and carry through the protected-walk cause.
    pub(crate) fn open_for_launch<E: From<Unprotected>>(home: &Path, target: E) -> Result<Self, E> {
        match Self::open(home) {
            Ok(home) => Ok(home),
            Err(HomeError::Address) => Err(target),
            Err(HomeError::Protected(cause)) => Err(cause.into()),
        }
    }

    /// Recheck the site's directory and carry a walk failure through launch.
    pub(crate) fn check_site_for_launch<E>(
        &self,
        kept_site: impl FnOnce(io::Error) -> E,
    ) -> Result<(), E> {
        self.open_site()
            .and_then(|seat| unchanged(&self.anchor, &self.site, seat.as_fd()))
            .map_err(kept_site)
    }

    pub(crate) fn create_store(&self, prefix: &str) -> io::Result<(PathBuf, OwnedFd)> {
        let below = self.site.join(format!("{prefix}{}", uuid::Uuid::new_v4()));
        let held = private_dir(&self.anchor, &below, Existing::Keep)?;
        unchanged(&self.anchor, &below, held.as_fd())?;
        Ok((self.anchor.path().join(below), held))
    }

    pub(crate) fn open_store(&self, home: &Path, prefix: &str) -> Result<File, StoreOpenError> {
        let root = self.anchor.path().join(&self.site);
        let name = home
            .file_name()
            .filter(|name| name.to_str().is_some_and(|name| name.starts_with(prefix)))
            .ok_or(StoreOpenError::Address)?;
        if root.join(name).as_os_str() != home.as_os_str()
            || !home.to_str().is_some_and(is_clean_transcript_path)
        {
            return Err(StoreOpenError::Address);
        }
        let seat = self.open_site()?;
        Ok(open_dir(&seat, name)?)
    }

    fn open_site(&self) -> io::Result<OwnedFd> {
        private_dir(&self.anchor, &self.site, Existing::Keep)
    }
}

fn seat_name(name: &OsStr) -> bool {
    name.to_str().is_some_and(|name| name.starts_with("kept-"))
}

fn attempt_name(name: &OsStr) -> bool {
    name.to_str().and_then(|text| {
        uuid::Uuid::try_parse(text)
            .ok()
            .map(|id| id.to_string() == text)
    }) == Some(true)
}

pub(crate) fn open_dir(at: impl AsFd, name: impl rustix::path::Arg) -> io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC;
    Ok(File::from(openat(at, name, flags, Mode::empty())?))
}
