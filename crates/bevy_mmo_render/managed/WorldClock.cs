using System;

readonly record struct WorldClock(long Revision, double GameSeconds, long EffectiveUnixMilliseconds, double Rate, string Operator) {
    public const double MaxRate = 3600;
    public const double MinGameSeconds = -62135596800;
    public const double MaxGameSeconds = 253402300799;

    public bool IsValid =>
        Revision > 0 && EffectiveUnixMilliseconds > 0 &&
        GameSeconds is >= MinGameSeconds and <= MaxGameSeconds &&
        Rate is >= 0 and <= MaxRate && !string.IsNullOrWhiteSpace(Operator);

    public double At(long unixMilliseconds) =>
        Math.Clamp(GameSeconds + Math.Max(0, unixMilliseconds - EffectiveUnixMilliseconds) * (Rate / 1000),
            MinGameSeconds, MaxGameSeconds);

    public WorldClock Change(long unixMilliseconds, double? gameSeconds, double rate, string actor) {
        var next = new WorldClock(checked(Revision + 1), gameSeconds ?? At(unixMilliseconds), unixMilliseconds, rate, actor);
        if (!next.IsValid || unixMilliseconds < EffectiveUnixMilliseconds)
            throw new ArgumentException($"世界时钟值无效 日期秒={gameSeconds} 倍速={rate} 生效毫秒={unixMilliseconds}");
        return next;
    }
}
