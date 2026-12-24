//! Pure logic, unit-tested on any OS: no Windows calls here. Much of it began
//! as a port of snowdrift-gnome's `src/core/`; the rest exists only here.

pub mod bottom_pile;
pub mod drag;
pub mod falls;
pub mod flake_shapes;
pub mod frame_stats;
pub mod heightmap;
pub mod icon;
pub mod layers;
pub mod ledges;
pub mod particles;
pub mod pause;
pub mod pile_state;
pub mod retry;
pub mod rng;
pub mod santa;
pub mod settings;
pub mod side_resize;
pub mod snowfield;
pub mod spans;
pub mod spindrift;
pub mod startup;
pub mod text_file;
pub mod update;
pub mod wind;
