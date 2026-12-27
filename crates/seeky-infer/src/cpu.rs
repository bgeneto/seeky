//! The processor of this computer: what the system says about its cores. Only
//! Windows answers so far.

mod topology;

pub use topology::cpu_topology;
