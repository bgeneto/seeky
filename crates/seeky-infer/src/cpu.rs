//! The processor of this computer: what the system says about its cores, and
//! how a thread asks for one kind of them. Only Windows answers so far.

mod place;
mod topology;

pub(crate) use place::PlacedThreads;
pub use place::SystemPlacer;
pub use topology::cpu_topology;
