using System;

readonly record struct WeatherLayers(float Cloud, float Rain, float Fog);
sealed record WeatherPattern(int Weight, float Cloud, float Rain, float Fog);
sealed record MapClimate(ulong Seed, int DurationSeconds, int TransitionSeconds, WeatherPattern[][] Seasons);
readonly record struct WeatherPlan(long Start, long End, long Next, WeatherLayers From, WeatherLayers To) {
    public static WeatherPlan At(double gameSeconds, MapClimate climate, TimeSpan utcOffset) {
        long slot = (long)Math.Floor(gameSeconds / climate.DurationSeconds);
        long start = slot * climate.DurationSeconds;
        return new(start, start + climate.TransitionSeconds, start + climate.DurationSeconds,
            Pick(slot - 1, climate, utcOffset), Pick(slot, climate, utcOffset));
    }

    static WeatherLayers Pick(long slot, MapClimate climate, TimeSpan utcOffset) {
        // 每段按种子和段号直接取样，支持逆向校时和跨年跳转。
        long seconds = Math.Clamp(slot * climate.DurationSeconds + (long)utcOffset.TotalSeconds,
            (long)WorldClock.MinGameSeconds, (long)WorldClock.MaxGameSeconds);
        int season = DateTimeOffset.FromUnixTimeSeconds(seconds).Month % 12 / 3;
        var patterns = climate.Seasons[season];
        uint total = 0;
        foreach (var pattern in patterns) total += (uint)pattern.Weight;
        uint target = (uint)(Mix(unchecked((ulong)slot + climate.Seed)) % total);
        foreach (var pattern in patterns) {
            uint weight = (uint)pattern.Weight;
            if (target < weight) return new(pattern.Cloud, pattern.Rain, pattern.Fog);
            target -= weight;
        }
        throw new InvalidOperationException("天气权重累计值错误");
    }

    static ulong Mix(ulong n) {
        unchecked {
            n += 0x9e3779b97f4a7c15;
            n = (n ^ (n >> 30)) * 0xbf58476d1ce4e5b9;
            n = (n ^ (n >> 27)) * 0x94d049bb133111eb;
            return n ^ (n >> 31);
        }
    }
}
