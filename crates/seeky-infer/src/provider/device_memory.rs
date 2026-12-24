//! Whether a graphics card has room for a model (SPEC-0012-R68).
//!
//! A card that other programs fill accepts one more session: the system moves
//! memory to RAM, and every run becomes many times slower. So the free memory is
//! read once, right before a session is created, and never in between.

use seeky_core::{GpuVendor, ProviderKind};
use std::sync::Arc;

const GIB: u64 = 1 << 30;
/// Sessions on smaller cards rely on shared memory anyway.
const MIN_CHECKED: u64 = 3 * GIB;
/// What the text model, the reranker, and their buffers need together.
const MIN_ROOM: u64 = 3 * GIB / 2;

/// The memory of one graphics card, in bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CardMemory {
    pub(crate) vendor: GpuVendor,
    /// Memory of its own.
    pub(crate) dedicated: u64,
    /// What all programs use of it, Seeky included.
    pub(crate) used: u64,
    /// What Seeky uses of it.
    pub(crate) own: u64,
}

impl CardMemory {
    /// Whether a model does not fit into what other programs leave.
    fn lacks_room(self) -> bool {
        let checked = match self.vendor {
            GpuVendor::Nvidia | GpuVendor::Intel => self.dedicated >= MIN_CHECKED,
            // Integrated AMD graphics can report several GiB of system memory
            // as their own.
            _ => false,
        };
        let others = self.used.saturating_sub(self.own);
        checked && self.dedicated.saturating_sub(others) < MIN_ROOM
    }
}

/// Reads the card that a session would use. `None` when it is not known which
/// one that is, or when the system does not tell.
pub(crate) type CardReader = Arc<dyn Fn() -> Option<CardMemory> + Send + Sync>;

/// Whether the card of `provider` has no room for a session now.
pub(crate) fn lacks_room(read: &CardReader, provider: ProviderKind) -> bool {
    provider == ProviderKind::WebGpu && read().is_some_and(CardMemory::lacks_room)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    fn card(vendor: GpuVendor, dedicated: u64, used: u64, own: u64) -> CardMemory {
        CardMemory {
            vendor,
            dedicated,
            used,
            own,
        }
    }

    // SPEC-0012-R68
    #[test]
    fn own_memory_does_not_count_as_used() {
        let full = card(GpuVendor::Nvidia, 8 * GIB, 7 * GIB, 0);
        assert!(full.lacks_room());
        assert!(!CardMemory { own: GIB, ..full }.lacks_room());
        // The two numbers come from different calls.
        let own = 8 * GIB;
        assert!(!CardMemory { own, ..full }.lacks_room());
    }

    // SPEC-0012-R68
    #[test]
    fn a_card_needs_one_and_a_half_gib() {
        let with_room = |room| card(GpuVendor::Nvidia, 24 * GIB, 24 * GIB - room, 0);
        assert!(!with_room(1_536 * MIB).lacks_room());
        assert!(with_room(1_535 * MIB).lacks_room());
        // More resident than the card has: a driver that counts differently.
        assert!(card(GpuVendor::Intel, 4 * GIB, 5 * GIB, 0).lacks_room());
    }

    // SPEC-0012-R68
    #[test]
    fn small_and_shared_memory_cards_are_not_checked() {
        for (vendor, dedicated, label) in [
            (GpuVendor::Nvidia, 2 * GIB, "a small card"),
            (GpuVendor::Intel, 128 * MIB, "integrated graphics"),
            (GpuVendor::Amd, 16 * GIB, "maybe system memory"),
            (GpuVendor::Other, 8 * GIB, "an unknown vendor"),
        ] {
            assert!(
                !card(vendor, dedicated, dedicated, 0).lacks_room(),
                "{label}"
            );
        }
    }
}
