#!/usr/bin/env bash
# The app's shaders are compiled when it is built (#2313). Xcode 26 and later
# ship the Metal compiler as a separate download.
set -euo pipefail
xcrun metal --version 2>/dev/null || {
  xcodebuild -downloadComponent MetalToolchain
  xcrun metal --version
}
