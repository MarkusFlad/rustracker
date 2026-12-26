#![feature(no_core, lang_items, rustc_attrs, auto_traits)]
#![no_core]
#![allow(internal_features, dead_code, unused)]

#[path = "../preview/minicore_lang.rs"]
mod minicore_lang;
pub use minicore_lang::*;

#[path = "../src/api.rs"]
mod api;
#[path = "../src/fft.rs"]
mod fft;
#[path = "../src/font.rs"]
mod font;
#[path = "../src/gfx.rs"]
mod gfx;
#[path = "../src/hda_codec.rs"]
mod hda_codec;
#[path = "../src/math.rs"]
mod math;
#[path = "../src/replayer.rs"]
mod replayer;
#[path = "../src/spectrum.rs"]
mod spectrum;
#[path = "../src/vis.rs"]
mod vis;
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
mod voxel_space;

#[path = "linux.rs"]
mod linux;
pub(crate) use linux::play::{tsc, CUBE_T};
