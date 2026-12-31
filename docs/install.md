# Install and open Scribbler

## Windows x64

1. Open [Releases](https://github.com/jawight/scribbler/releases) and download
   the `Scribbler-…-windows-x64.zip` asset. This is the app ZIP. GitHub also
   lists source archives.
2. Extract the ZIP to a folder you can write to and open `Scribbler.exe` from
   that folder. The published Windows package is unsigned. If Windows or a
   workplace policy blocks it, check with your administrator before proceeding.
3. On the welcome screen choose **New Project…** and save your practice
   project as a `.scbr` file. Follow the [beginner guide](beginner-guide.md)
   to write and export a short draft.

The download is for x64 Windows. Native Windows ARM64 and minimum Windows
version compatibility have yet to be verified.

## macOS

The public release listed when this guide was written has a Windows ZIP.
To run Scribbler on macOS from a source checkout, use a Rust toolchain that
supports Rust edition 2024 and run this from the repository root:

```sh
cargo run --locked --bin scribbler
```

On first launch, choose **New Project…** or open **Help → Interactive
Tutorial**. The [beginner guide](beginner-guide.md) uses the same project
workflow on both platforms.
