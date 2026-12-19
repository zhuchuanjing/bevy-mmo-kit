using System;

readonly record struct WeatherLayers(float Cloud, float Rain, float Fog, float Snow);
readonly record struct GroundWeather(float Wetness, float SnowCover);
sealed record WeatherPattern(int Weight, float Cloud, float Rain, float Fog, float Snow = 0);
sealed record MapClimate(ulong Seed, int DurationSeconds, int TransitionSeconds, WeatherPattern[][] Seasons);
readonly record struct WeatherPlan(long Start, long End, long Next, WeatherLayers From, WeatherLayers To,
    GroundWeather GroundFrom, GroundWeather GroundTo) {
    public static WeatherPlan At(double gameSeconds, MapClimate climate, TimeSpan utcOffset) {
        long slot = (long)Math.Floor(gameSeconds / climate.DurationSeconds);
        long start = slot * climate.DurationSeconds;
        var previous = Pick(slot - 1, climate, utcOffset);
        var current = Pick(slot, climate, utcOffset);
        return new(start, start + climate.TransitionSeconds, start + climate.DurationSeconds, previous, current,
            GroundBefore(slot, climate, utcOffset), GroundBefore(slot + 1, climate, utcOffset));
    }

    // 使用确定的历史区间复算。重登、传送和逆向校时都从相同的地表状态开始。
    static GroundWeather GroundBefore(long slot, MapClimate climate, TimeSpan utcOffset) {
        float hours = climate.DurationSeconds / 3600f;
        float dry = MathF.Pow(0.20f, hours);
        float deposition = 1 - MathF.Pow(0.24f, hours);
        float wetness = 0, cover = 0;
        for (long past = slot - 12; past < slot; past++) {
            var layers = Pick(past, climate, utcOffset);
            float melt = MathF.Pow(0.74f - layers.Rain * 0.45f, hours);
            float lostSnow = cover * (1 - melt) * (1 - layers.Snow);
            cover = Math.Clamp(cover - lostSnow + (1 - cover) * layers.Snow * deposition, 0, 1);
            wetness = Math.Clamp(wetness * dry + (1 - dry) * layers.Rain + lostSnow * 0.5f, 0, 1);
        }
        return new(wetness, cover);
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
            if (target < weight) return new(pattern.Cloud, pattern.Rain, pattern.Fog, pattern.Snow);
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
