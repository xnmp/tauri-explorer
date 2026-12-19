# #2208: explain the kernel's catch-all mount failure

**Symptom.** Mounting a USB NTFS drive failed with UDisks' raw text, "wrong fs type, bad option, bad superblock … missing codepage or helper program, or other error". That message names neither the cause nor the fix (#2085).

**Cause.** Windows marks an NTFS volume dirty after an unsafe removal, Fast Startup or hibernation, and the kernel's `ntfs3` driver refuses a dirty volume unless it is given `force`. mount(2) reports that, and a missing driver, as the same `EINVAL` text. Only the kernel log tells them apart.

**Fix.** `linux_volumes::wrong_fs_type_hint` is a pure function of the filesystem type (UDisks `IdType`, now kept on `Volume`), the raw error and whether the system has a driver (from `/proc/filesystems` or a `mount.<type>` helper). It replaces the catch-all text for NTFS and exFAT and keeps the raw message otherwise. The dirty flag itself is not read: an unprivileged process cannot open the block device.

**Lesson.** When an OS error is a catch-all, classify from facts the app already holds (here the filesystem type and the driver table) rather than adding probes. A forced read-write mount is never offered, because it risks corrupting the filesystem.
