// Crate root of the UEFI build: the whole library (replayer, FFT, renderer, API) as in the
// DOS build (with `--cfg dos`: 320 x 200, fixed-point mixer, the same views and benchmark),
// the part shared with DOS (dos/play.rs, dos/hda.rs) and the UEFI layer (uefi/uefi.rs),
// compiled for 64-bit x86 without `core` (the minicore stand-in from preview/). uefi/build.sh
// links it with uefi/rt64.asm into BOOTX64.EFI, or with uefi/harness.c into a Linux program
// that plays the firmware for the tests.
#![feature(no_core, lang_items, rustc_attrs, auto_traits)]
#![no_core]
#![allow(internal_features, dead_code, unused)]

#[path = "../preview/minicore_lang.rs"]
mod minicore_lang;
pub use minicore_lang::*;

#[path = "../src/api.rs"]
pub mod api;
#[path = "../src/fft.rs"]
pub mod fft;
#[path = "../src/font.rs"]
pub mod font;
#[path = "../src/gfx.rs"]
pub mod gfx;
#[path = "../src/hda_codec.rs"]
mod hda_codec;
#[path = "../src/math.rs"]
pub mod math;
#[path = "../src/replayer.rs"]
pub mod replayer;
#[path = "../src/spectrum.rs"]
pub mod spectrum;
#[path = "../src/vis.rs"]
pub mod vis;
#[path = "../src/vis_bench.rs"]
mod vis_bench;
#[path = "../src/vis_cube.rs"]
mod vis_cube;
#[path = "../src/vis_demo.rs"]
mod vis_demo;
#[path = "../src/vis_lake.rs"]
mod vis_lake;
#[path = "../src/vis_mandel.rs"]
mod vis_mandel;
#[path = "../src/vis_osc.rs"]
mod vis_osc;
#[path = "../src/vis_spec.rs"]
mod vis_spec;
#[path = "../src/vis_ui.rs"]
mod vis_ui;
#[path = "../src/vis_voxel.rs"]
mod vis_voxel;
#[path = "../src/voxel_space.rs"]
pub mod voxel_space;

mod uefi;
/// For the cube's part of the benchmark details (vis_cube.rs).
pub(crate) use uefi::play::{tsc, CUBE_T};
