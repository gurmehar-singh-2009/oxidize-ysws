<picture>
    <source srcset="https://cdn.hackclub.com/01a24753-cecb-7d1a-8697-7103fe4c7cbf/ferris_hc.jpg" media="(prefers-color-scheme: dark)">
    <img src="https://cdn.hackclub.com/01a24753-cecb-7d1a-8697-7103fe4c7cbf/ferris_hc.jpg" alt="Leptos Logo">
</picture>

# Oxidize YSWS

This is the official repository for the HackClub Oxidize YSWS Program.

## Getting Started

If you don't have `cargo-leptos` and `bun` installed you can install them with

```bash
cargo install cargo-leptos --locked
curl -fsSL https://bun.sh/install | bash # Only on MacOS and Linux, for Windows see: https://bun.com/get
```

Then, clone the repo:

```bash
git clone https://github.com/gurmehar-singh-2009/oxidize-ysws.git
```

## Running the project

```bash
cd oxidize

# cd into end2end testing dir and build using Bun
cd end2end
bun i

# cd out, and start leptos watch cmd
cd ..
cargo leptos watch
```


## Installing Additional Tools

By default, `cargo-leptos` uses `nightly` Rust, `cargo-generate`, and `sass`. If you run into any trouble, you may need to install one or more of these tools.

1. `rustup toolchain install nightly --allow-downgrade` - make sure you have Rust nightly
2. `rustup target add wasm32-unknown-unknown` - add the ability to compile Rust to WebAssembly
3. `cargo install cargo-generate` - install `cargo-generate` binary (should be installed automatically in future)
4. `npm install -g sass` - install `dart-sass` (should be optional in future
5. Run `npm install` in end2end subdirectory before test

## Compiling for Release

```bash
cargo leptos build --release
```

Will generate your server binary in target/release and your site package in target/site

## Testing

```bash
cargo leptos end-to-end
```

```bash
cargo leptos end-to-end --release
```

Cargo-leptos uses Playwright as the end-to-end test tool.
Tests are located in end2end/tests directory.

## Executing a Server on a Remote Machine Without the Toolchain
After running a `cargo leptos build --release` the minimum files needed are:

1. The server binary located in `target/server/release`
2. The `site` directory and all files within located in `target/site`

Copy these files to your remote server. The directory structure should be:
```text
oxidize
site/
```
Set the following environment variables (updating for your project as needed):
```sh
export LEPTOS_OUTPUT_NAME="oxidize"
export LEPTOS_SITE_ROOT="site"
export LEPTOS_SITE_PKG_DIR="pkg"
export LEPTOS_SITE_ADDR="127.0.0.1:3000"
export LEPTOS_RELOAD_PORT="3001"
```
Finally, run the server binary.

## Assets disclaimer

Assets used throughout this program were taken from the `#rusty-arts` channel in the Rust Community Discord Server.
discord.gg/rust-lang-community
