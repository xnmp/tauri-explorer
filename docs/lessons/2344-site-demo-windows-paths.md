# The website's demo never started on Windows (#2344)

**Symptom:** on Windows, the live demo showed only its splash, then "The live window did not start". Linux and macOS were fine.

**Cause:** `isWindows` reads the visitor's `navigator.platform`, and navigation converts paths to backslashes when it is true. The demo's files are a POSIX fixture, so `/home/varda` became `\home\varda`, the first listing failed, and the app never reported ready.

**Fix:** `isWindows` is false in the demo build (`VITE_SITE_DEMO=1`). The platform that matters is the one the files live on, not the one the browser runs on.

**Check for it:** a changed user agent does not reproduce this. Override `navigator.platform` to `Win32`, or use a real Windows browser, before deploying the site.

**Follow-up (#2346):** the first fix read `import.meta.env` directly in `domain/platform.ts`, which the native E2E specs load in plain Node, where it is undefined. Domain modules must load without Vite; run `bun run check:e2e:tauri` after touching one.
