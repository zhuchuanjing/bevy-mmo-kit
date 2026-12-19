using System;
using System.Numerics;
using static System.Math;

// 方向使用场景 +X、+Y、+Z。北向角从 -Z 朝 +X 量取。
readonly record struct CelestialSite(double Latitude, double Longitude, double North);
readonly record struct CelestialSky(Vector3 Sun, Vector3 Moon, Vector3 Pole, Vector3 Meridian, double MoonPhase) {
    const double Rad = PI / 180;
    static double S(double degrees) => Sin(degrees * Rad);
    static double C(double degrees) => Cos(degrees * Rad);
    static double Wrap(double degrees) => (degrees % 360 + 360) % 360;

    public static CelestialSky At(double seconds, CelestialSite site) {
        double j2000 = (seconds - 946728000) / 86400;
        double d = j2000 + 1.5;
        double sidereal = Wrap(280.46061837 + 360.98564736629 * j2000 + site.Longitude);
        double obliquity = 23.4393 - 3.563e-7 * d;

        // 美国海军天文台的近似太阳坐标。
        double solarAnomaly = Wrap(357.529 + .98560028 * j2000);
        double solarLongitude = Wrap(280.459 + .98564736 * j2000 + 1.915 * S(solarAnomaly) + .020 * S(2 * solarAnomaly));
        var sun = Horizontal(solarLongitude, 0, obliquity, sidereal, site, 0);

        // Schlyter 的月轨元素及主要摄动项。距离以地球半径计。
        double node = Wrap(125.1228 - .0529538083 * d);
        double periapsis = Wrap(318.0634 + .1643573223 * d);
        double anomaly = Wrap(115.3654 + 13.0649929509 * d);
        const double eccentricity = .0549;
        double eccentric = anomaly + S(anomaly) * eccentricity / Rad * (1 + eccentricity * C(anomaly));
        double x = C(eccentric) - eccentricity, y = S(eccentric) * Sqrt(1 - eccentricity * eccentricity);
        double argument = Atan2(y, x) / Rad + periapsis;
        double longitude = Atan2(S(node) * C(argument) + C(node) * S(argument) * C(5.1454),
            C(node) * C(argument) - S(node) * S(argument) * C(5.1454)) / Rad;
        double latitude = Asin(S(argument) * S(5.1454)) / Rad;
        double elongation = Wrap(node + periapsis + anomaly - (282.9404 + 4.70935e-5 * d + solarAnomaly));
        double f = Wrap(periapsis + anomaly);
        longitude += -1.274 * S(anomaly - 2 * elongation) + .658 * S(2 * elongation) - .186 * S(solarAnomaly)
            - .059 * S(2 * anomaly - 2 * elongation) - .057 * S(anomaly - 2 * elongation + solarAnomaly)
            + .053 * S(anomaly + 2 * elongation) + .046 * S(2 * elongation - solarAnomaly)
            + .041 * S(anomaly - solarAnomaly) - .035 * S(elongation) - .031 * S(anomaly + solarAnomaly)
            - .015 * S(2 * f - 2 * elongation) + .011 * S(anomaly - 4 * elongation);
        latitude += -.173 * S(f - 2 * elongation) - .055 * S(anomaly - f - 2 * elongation)
            - .046 * S(anomaly + f - 2 * elongation) + .033 * S(f + 2 * elongation) + .017 * S(2 * anomaly + f);
        double distance = 60.2666 * Sqrt(x * x + y * y) - .58 * C(anomaly - 2 * elongation) - .46 * C(2 * elongation);
        var moon = Horizontal(longitude, latitude, obliquity, sidereal, site, 1 / distance);
        return new(sun, moon, Equatorial(0, 1, 0, site, 0), Equatorial(1, 0, sidereal, site, 0),
            Wrap(longitude - solarLongitude) / 360);
    }

    static Vector3 Horizontal(double longitude, double latitude, double tilt, double sidereal, CelestialSite site, double parallax) {
        double x = C(longitude) * C(latitude);
        double y = S(longitude) * C(latitude) * C(tilt) - S(latitude) * S(tilt);
        double z = S(longitude) * C(latitude) * S(tilt) + S(latitude) * C(tilt);
        return Equatorial(Sqrt(x * x + y * y), z, sidereal - Atan2(y, x) / Rad, site, parallax);
    }

    static Vector3 Equatorial(double cosDec, double sinDec, double hour, CelestialSite site, double parallax) {
        double east = -cosDec * S(hour);
        double north = sinDec * C(site.Latitude) - cosDec * C(hour) * S(site.Latitude);
        double up = sinDec * S(site.Latitude) + cosDec * C(hour) * C(site.Latitude) - parallax;
        return Vector3.Normalize(new((float)(east * C(site.North) + north * S(site.North)), (float)up,
            (float)(east * S(site.North) - north * C(site.North))));
    }
}
