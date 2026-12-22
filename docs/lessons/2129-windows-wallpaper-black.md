# #2129: "Set as background" on Windows gave a black desktop

`SystemParametersInfo(SPI_SETDESKWALLPAPER)` reports success for a file it
cannot open or decode, and the desktop turns black. Two inputs could do that:

- **Format.** The menu offers WebP and GIF, but the call documents only BMP and
  JPEG (PNG works). Windows decodes WebP only with an extra codec.
  `wallpaper/windows_picture.rs` now gives Windows a PNG copy
  (`%LOCALAPPDATA%\tauri-explorer\wallpaper.png`). The contents decide, not the
  name, since pictures saved from the web are often WebP called `.jpg`. A
  picture that does not decode is now an error instead of a black desktop.
- **Path.** The canonical path of a file on a share, a mapped drive or WSL is
  `\\?\UNC\server\share\…`. Cutting off `\\?\` left `UNC\server\…`, which names
  nothing. The Windows call now gets `std::path::absolute`, which never makes
  the path verbatim, so there is no prefix to cut.

TIFF is passed as it is: Windows has a decoder for it and this crate does not.

The report named neither the format nor the location, so which of the two it was
is unknown, and neither was run on Windows. The conversion is tested on every
platform.
