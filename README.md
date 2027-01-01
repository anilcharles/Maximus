<div align="center">

<img src="assets/logo.svg" width="112" alt="">

# Maximus

**An open-source game engine, written in Rust and built with AI.**

![Morning light in a misty fir forest, with ferns and a fallen trunk, path traced by Maximus](docs/images/forest.jpg)

[![Website](https://img.shields.io/badge/Website-FF7A00?style=for-the-badge)](https://anilcharles.github.io/Maximus/)
[![Docs](https://img.shields.io/badge/Docs-D95300?style=for-the-badge)](https://anilcharles.github.io/Maximus/docs/)
[![Discord](https://img.shields.io/badge/Discord-5865F2?style=for-the-badge&logo=discord&logoColor=white)](https://discord.gg/3tzEaXnjR2)
[![CI](https://img.shields.io/github/actions/workflow/status/anilcharles/Maximus/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/anilcharles/Maximus/actions/workflows/ci.yml?query=branch%3Amain)
[![Rust](https://img.shields.io/badge/Rust-2024-15161A?style=for-the-badge&logo=rust)](https://rustup.rs)
[![macOS, Windows, Linux](https://img.shields.io/badge/macOS_%7C_Windows_%7C_Linux-555555?style=for-the-badge)](CONTRIBUTING.md)

</div>

Maximus is a tool for making 3D games. Build a scene in its editor, light it, write the game in Rust and press Play.
It is at an early stage: games run inside Maximus and can't be exported as programs of their own yet.

## See more on the website

<table>
<tr>
<td width="50%"><a href="https://anilcharles.github.io/Maximus/"><img src="site/src/assets/editor-mountains.jpg" alt="The Maximus editor with a snowy mountain in the viewport"></a><br><b><a href="https://anilcharles.github.io/Maximus/">Website</a></b><br>See what Maximus can do</td>
<td width="50%"><a href="https://anilcharles.github.io/Maximus/docs/#code"><img src="site/src/assets/editor-code.jpg" alt="The script of a coin, open in the editor"></a><br><b><a href="https://anilcharles.github.io/Maximus/docs/#code">Make a game</a></b><br>Write it in Rust, step by step</td>
</tr>
<tr>
<td width="50%"><a href="https://anilcharles.github.io/Maximus/docs/"><img src="assets/screenshot.png" alt="The Maximus editor with a courtyard"></a><br><b><a href="https://anilcharles.github.io/Maximus/docs/">Docs</a></b><br>Get started with the editor</td>
<td width="50%"><a href="https://anilcharles.github.io/Maximus/docs/#materials"><img src="assets/material-editor.png" alt="The Material Editor: a ball with bricks and moss, and its nodes"></a><br><b><a href="https://anilcharles.github.io/Maximus/docs/#materials">Materials</a></b><br>Build them from nodes</td>
</tr>
</table>

**[3D models](https://anilcharles.github.io/Maximus/assets/)**: turn them around in your browser and download them for your own scenes.

## Get it

You need Git, [Rust](https://rustup.rs) and a C++ compiler. The first build takes a few minutes.

```sh
git clone https://github.com/anilcharles/Maximus.git
cd Maximus
cargo run --release
```

[More about building and starting it](https://anilcharles.github.io/Maximus/docs/#build). Ready-made downloads will be on the [releases page](https://github.com/anilcharles/Maximus/releases), starting with version 0.1.0.

## Limitations

Maximus is built on a Mac with Apple's M1 Max. Windows is supported and every change is built, started and tested there, but so far without a real graphics card. There is no guarantee that it runs on every device, older or newer.

## License

Maximus is open source under the [MIT License](LICENSE): anyone may use, change and share it for free, also in games they sell. The libraries, fonts and models it uses have licenses of their own.

[Contributing](CONTRIBUTING.md) · [Research: demand-driven light probes](docs/research/demand-driven-light-probes.pdf) · The forest uses free models from [Poly Haven](https://polyhaven.com) (CC0).
