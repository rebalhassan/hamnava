//! What the current internet connection costs to use.
use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};

/// Whether Windows says the internet connection is metered: paid by use, or capped.
///
/// False when offline or when Windows can't say.
///
/// # Examples
/// ```
/// if hamnava_platform_windows::metered_connection() {
///     println!("ask before a large download");
/// }
/// ```
#[must_use]
pub fn metered_connection() -> bool {
    let cost = || -> windows::core::Result<NetworkCostType> {
        NetworkInformation::GetInternetConnectionProfile()?
            .GetConnectionCost()?
            .NetworkCostType()
    };
    cost().is_ok_and(is_metered)
}

fn is_metered(cost: NetworkCostType) -> bool {
    cost == NetworkCostType::Fixed || cost == NetworkCostType::Variable
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_capped_or_paid_connections_are_metered() {
        assert!(is_metered(NetworkCostType::Fixed));
        assert!(is_metered(NetworkCostType::Variable));
        assert!(!is_metered(NetworkCostType::Unrestricted));
        assert!(!is_metered(NetworkCostType::Unknown));
    }

    #[test]
    fn asking_windows_never_panics() {
        let _ = metered_connection();
    }
}
