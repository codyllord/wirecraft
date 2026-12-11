//! How far a sky-wave hop carries, from its takeoff angle: the textbook one-hop geometry
//! of a thin reflecting layer over a spherical Earth. No ionosphere model (no MUF, no
//! absorption, no tilt): it says where an angle lands, not whether the band is open.

/// Mean Earth radius, km.
pub const EARTH_RADIUS_KM: f64 = 6371.0;
/// Typical reflection heights, km.
pub const F2_LAYER_KM: f64 = 300.0;
pub const E_LAYER_KM: f64 = 110.0;

/// Ground distance of one hop leaving at `elevation_deg` above the horizon and turning at
/// `layer_km`, along the Earth's surface.
pub fn one_hop_km(elevation_deg: f64, layer_km: f64) -> f64 {
    let (r, e) = (EARTH_RADIUS_KM, elevation_deg.to_radians());
    let central = std::f64::consts::FRAC_PI_2 - e - (r * e.cos() / (r + layer_km)).asin();
    2.0 * r * central
}

/// The takeoff angle whose one hop covers `distance_km`, if one hop can.
pub fn elevation_for_km(distance_km: f64, layer_km: f64) -> Option<f64> {
    if !(distance_km > 0.0 && distance_km <= one_hop_km(0.0, layer_km)) {
        return None;
    }
    // one_hop_km falls steadily from the horizon to the zenith: bisect
    let (mut lo, mut hi) = (0.0, 90.0);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if one_hop_km(mid, layer_km) > distance_km {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(0.5 * (lo + hi))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textbook_distances() {
        // the longest single F2 hop is about 4000 km, E about 2000 km
        assert!((one_hop_km(0.0, F2_LAYER_KM) - 3836.0).abs() < 5.0);
        assert!((one_hop_km(0.0, E_LAYER_KM) - 2350.0).abs() < 30.0);
        // straight up comes straight down
        assert!(one_hop_km(90.0, F2_LAYER_KM).abs() < 1e-6);
        // a low layer at a steep angle hardly sees the curvature: 2 h / tan(e)
        let flat = 2.0 * 10.0 / 60f64.to_radians().tan();
        assert!((one_hop_km(60.0, 10.0) - flat).abs() < 0.01 * flat);
        // a high one lands short of the flat figure: the layer curves down towards the ray
        assert!(one_hop_km(60.0, F2_LAYER_KM) < 2.0 * F2_LAYER_KM / 60f64.to_radians().tan());
    }

    #[test]
    fn distance_and_angle_invert() {
        for e in [1.0, 5.0, 12.5, 30.0, 70.0] {
            let d = one_hop_km(e, F2_LAYER_KM);
            assert!((elevation_for_km(d, F2_LAYER_KM).unwrap() - e).abs() < 1e-6);
        }
        assert!(elevation_for_km(5000.0, F2_LAYER_KM).is_none());
        assert!(elevation_for_km(-1.0, F2_LAYER_KM).is_none());
    }
}
