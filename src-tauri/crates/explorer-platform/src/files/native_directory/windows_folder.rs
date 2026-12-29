use super::*;

impl Directory {
    /// Opens the folder `path` itself, not what a link there leads to, to empty
    /// it with [`Self::remove`] and then [`Self::remove_self`].
    pub fn open_to_remove(path: &Path) -> io::Result<Self> {
        Self::open_itself(path, DIRECTORY_ACCESS | DELETE)
    }

    /// Opens the folder `path` itself, for renames into it. Only
    /// [`Self::open`] also refuses a link above it.
    pub fn open_folder(path: &Path) -> io::Result<Self> {
        Self::open_itself(path, DIRECTORY_ACCESS)
    }

    /// Where the folder is, as the disk spells it.
    pub fn final_path(&self) -> io::Result<PathBuf> {
        crate::files::windows_recycle::final_path(&self.file)
    }

    fn open_itself(path: &Path, access: FILE_ACCESS_RIGHTS) -> io::Result<Self> {
        let file = OpenOptions::new()
            .access_mode(access.0)
            .share_mode(SHARE_ALL.0)
            .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
            .open(path)?;
        ensure_kind(&file, EntryKind::Directory, true)?;
        Ok(Self { file })
    }
}
