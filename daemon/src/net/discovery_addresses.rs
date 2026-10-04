//! How advertised addresses update what we dial (docs/security/pre-production-plan.md, M6).
//! Pure; tested.

/// The addresses to keep for a machine after an mDNS advert. mDNS is
/// unauthenticated, so an advert may add places to try but never replaces the
/// ones we know, and changes nothing while the machine is connected.
pub fn merge(known: Option<&[String]>, advertised: &[String], connected: bool) -> Vec<String> {
    let Some(known) = known.filter(|k| !k.is_empty()) else {
        return advertised.to_vec();
    };
    if connected {
        return known.to_vec();
    }
    let mut out = known.to_vec();
    for a in advertised {
        if !out.contains(a) {
            out.push(a.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    /// Attack: a spoofed advert points a known machine at the attacker.
    #[test]
    fn a_spoofed_advert_cannot_redirect_a_connected_peer() {
        assert_eq!(merge(Some(&v(&["192.168.1.236:24800"])), &v(&["10.6.6.6:24800"]), true), v(&["192.168.1.236:24800"]));
    }

    #[test]
    fn offline_the_known_addresses_are_tried_first() {
        assert_eq!(
            merge(Some(&v(&["192.168.1.236:24800"])), &v(&["10.6.6.6:24800", "192.168.1.236:24800"]), false),
            v(&["192.168.1.236:24800", "10.6.6.6:24800"])
        );
    }

    #[test]
    fn a_new_machine_takes_what_it_advertises() {
        assert_eq!(merge(None, &v(&["192.168.1.9:24800"]), false), v(&["192.168.1.9:24800"]));
    }
}
