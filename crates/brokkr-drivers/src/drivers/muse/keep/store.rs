//! Open only the offered site's own store, with a lease across the visit.

use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use brokkr_core::seat::{muse_session_id, MUSE_SESSIONS_DIR, MUSE_TRANSCRIPT_FILE};
use rustix::fs::{flock, openat, Dir, FlockOperation, Mode, OFlags, CWD};
use serde::Deserialize;
use uuid::Uuid;

use super::{Decline, Receipt};
use crate::drivers::durable_home::{open_dir, DurableHome};

const PREFIX: &str = "brokkr-muse-store-";
const RECEIPT: &str = ".brokkr-receipt.json";

pub(super) struct Store {
    pub(super) path: PathBuf,
    pub(super) id: Uuid,
    pub(super) prior: Option<Receipt>,
    _lease: File,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    provider_id: String,
    persistence_locator: String,
    persistence_home: PathBuf,
}

impl Target {
    fn from_input(id: &str, input: &serde_json::Value) -> Result<Self, Decline> {
        let target = input
            .pointer("/resume_context/owned_target")
            .ok_or_else(invalid)?;
        let target: Self = crate::object::one(target).map_err(Decline::instance_changed)?;
        if target.provider_id != id || muse_session_id(&target.persistence_locator) != Some(id) {
            return Err(invalid());
        }
        Ok(target)
    }
}

impl Store {
    pub(super) fn cold(home: &DurableHome, boxed: bool) -> io::Result<Self> {
        let (path, fd) = home.create_store(PREFIX)?;
        let lease = open_dir(&fd, ".")?;
        flock(&lease, FlockOperation::NonBlockingLockExclusive)?;
        Ok(Self {
            path,
            id: if boxed {
                super::super::msp::command_id()
            } else {
                Uuid::new_v4()
            },
            prior: None,
            _lease: lease,
        })
    }

    pub(super) fn reopen(
        home: &DurableHome,
        id: &str,
        input: &serde_json::Value,
        workdir: &Path,
        boxed: bool,
    ) -> Result<Self, Decline> {
        let target = Target::from_input(id, input)?;
        let path = target.persistence_home;
        let lease = open_leased(home, &path)?;
        let prior = read_receipt(&lease).map_err(Decline::instance_changed)?;
        if boxed != prior.boxed.is_some() {
            return Err(invalid());
        }
        if prior.workdir != workdir {
            return Err(Decline::Directory {
                kept: prior.workdir,
                attempt: workdir.to_owned(),
            });
        }
        verify_log(&lease, id, &target.persistence_locator, &prior)?;
        Ok(Self {
            path,
            id: id.parse().map_err(Decline::instance_changed)?,
            prior: Some(prior),
            _lease: lease,
        })
    }

    pub(super) fn save(&self, receipt: &Receipt) -> io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.path)?;
        serde_json::to_writer(&mut file, receipt)?;
        file.flush()?;
        file.persist(self.path.join(RECEIPT))?;
        Ok(())
    }
}

fn open_leased(home: &DurableHome, path: &Path) -> Result<File, Decline> {
    let lease = home
        .open_store(path, PREFIX)
        .map_err(Decline::instance_changed)?;
    flock(&lease, FlockOperation::NonBlockingLockExclusive).map_err(Decline::instance_changed)?;
    Ok(lease)
}

fn read_receipt(lease: &File) -> io::Result<Receipt> {
    let mut file = regular(lease, RECEIPT)?;
    let size = file.metadata()?.len();
    Receipt::read(&mut file, size)
}

fn verify_log(
    lease: &File,
    id: &str,
    expected_locator: &str,
    prior: &Receipt,
) -> Result<(), Decline> {
    let (locator, mut file) = open_log(lease, id).map_err(Decline::instance_changed)?;
    if locator != expected_locator
        || !prior
            .matches_file(&locator, &mut file)
            .map_err(Decline::instance_changed)?
    {
        return Err(invalid());
    }
    Ok(())
}

fn invalid() -> Decline {
    Decline::instance_changed(io::Error::other(
        "muse kept session address or history differs",
    ))
}

fn regular(dir: &File, name: &str) -> io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = File::from(openat(dir, name, flags, Mode::empty())?);
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(io::Error::other("expected a nonempty regular file"));
    }
    Ok(file)
}

pub(in super::super) fn read_data(path: &Path, id: &str) -> io::Result<(String, Vec<u8>)> {
    let (locator, mut file) = open_log(&open_dir(CWD, path)?, id)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok((locator, bytes))
}

fn open_log(data: &File, id: &str) -> io::Result<(String, File)> {
    let mut root = data.try_clone()?;
    for name in MUSE_SESSIONS_DIR.split('/') {
        root = open_dir(&root, name)?;
    }
    let mut files = Vec::new();
    locate(&root, MUSE_SESSIONS_DIR, id, 3, &mut files)?;
    let mut files = files.into_iter();
    match (files.next(), files.next()) {
        (Some(log), None) => Ok(log),
        _ => Err(io::Error::other("expected one Muse session log")),
    }
}

fn locate(
    root: &File,
    path: &str,
    id: &str,
    depth: u8,
    files: &mut Vec<(String, File)>,
) -> io::Result<()> {
    for entry in Dir::read_from(root)? {
        let entry = entry?;
        let name = entry.file_name();
        if depth == 0 && name.to_bytes() == id.as_bytes() {
            let dir = open_dir(root, name)?;
            files.push((
                format!("{path}/{id}/{MUSE_TRANSCRIPT_FILE}"),
                regular(&dir, MUSE_TRANSCRIPT_FILE)?,
            ));
        } else if depth > 0 && name.to_bytes().iter().all(u8::is_ascii_digit) {
            let dir = open_dir(root, name)?;
            locate(
                &dir,
                &format!("{path}/{}", name.to_string_lossy()),
                id,
                depth - 1,
                files,
            )?;
        }
    }
    Ok(())
}
