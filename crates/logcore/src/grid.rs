//! Maidenhead locator helpers: centre point, distance and bearing.

pub fn to_latlon(grid: &str) -> Option<(f64, f64)> {
    let g: Vec<char> = grid.trim().to_ascii_uppercase().chars().collect();
    if g.len() < 4 || g.len() % 2 != 0 {
        return None;
    }
    let a = |c: char, base: char| (c as i32 - base as i32) as f64;
    if !('A'..='R').contains(&g[0]) || !('A'..='R').contains(&g[1]) || !g[2].is_ascii_digit() || !g[3].is_ascii_digit() {
        return None;
    }
    let mut lon = a(g[0], 'A') * 20.0 - 180.0 + a(g[2], '0') * 2.0;
    let mut lat = a(g[1], 'A') * 10.0 - 90.0 + a(g[3], '0');
    let (mut wlon, mut wlat) = (2.0, 1.0);
    if g.len() >= 6 && ('A'..='X').contains(&g[4]) && ('A'..='X').contains(&g[5]) {
        lon += a(g[4], 'A') * 5.0 / 60.0;
        lat += a(g[5], 'A') * 2.5 / 60.0;
        wlon = 5.0 / 60.0;
        wlat = 2.5 / 60.0;
    }
    Some((lat + wlat / 2.0, lon + wlon / 2.0))
}

/// Great-circle distance (km) and initial bearing (degrees) from a to b.
pub fn distance_bearing(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (lat1, lon1) = (a.0.to_radians(), a.1.to_radians());
    let (lat2, lon2) = (b.0.to_radians(), b.1.to_radians());
    let dlon = lon2 - lon1;
    let d = (lat1.sin() * lat2.sin() + lat1.cos() * lat2.cos() * dlon.cos()).clamp(-1.0, 1.0).acos();
    let y = dlon.sin() * lat2.cos();
    let x = lat1.cos() * lat2.sin() - lat1.sin() * lat2.cos() * dlon.cos();
    let brg = (y.atan2(x).to_degrees() + 360.0) % 360.0;
    (d * 6371.0, brg)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid() {
        let (lat, lon) = to_latlon("FN31pr").unwrap();
        assert!((lat - 41.729).abs() < 0.01 && (lon + 72.708).abs() < 0.01, "{lat} {lon}");
        let (d, b) = distance_bearing(to_latlon("FN31pr").unwrap(), to_latlon("JN61").unwrap());
        assert!(d > 6400.0 && d < 7000.0, "{d}");
        assert!(b > 40.0 && b < 65.0, "{b}");
        assert!(to_latlon("ZZ99").is_none());
    }
}
