use bevy_mmo_i18n::{Cache, Catalog, MemoryCache, compatible, format, language};

#[test]
fn preference_order() {
    for (input, expected) in [
        ("en_GB", "en"),
        ("ES-mx", "es"),
        ("zh-TW", "zh-Hant"),
        ("zh-hk", "zh-Hant"),
        ("zh-Hans-TW", "zh"),
        ("zh-Hant-CN", "zh-Hant"),
        ("zh", "zh"),
    ] {
        assert_eq!(
            language(["", "und", "!", input, "de"]).as_deref(),
            Some(expected)
        );
    }
    assert_eq!(language(["-", "und", "en--US", "x"]), None);
}

#[test]
fn values_are_not_templates() {
    assert_eq!(format("{1}: {0}", &["{1}", "A"]).as_deref(), Some("A: {1}"));
    assert!(compatible("{0} {1} {0}", "{1}-{0}-{0}"));
    for invalid in [
        "{0}", "{0}{0}", "{00}{1}", "{0}{2}", "}{0}{1}", "{0}{1}{}", "",
    ] {
        assert!(!compatible("{0}{1}", invalid));
    }
    assert!(format("{2}", &["a"]).is_none());
    assert!(compatible("Radio", "Radio"));
}

#[test]
fn shared_cache_and_curated_priority() {
    let mut cache = MemoryCache::default();
    let mut first = Catalog::new("en", "de");
    let mut second = Catalog::new("en", "de");
    for n in ["3", "7"] {
        first.render(&cache, "{0} points", &[n]);
    }
    first.render(&cache, "Save", &[]);
    let batch = first.take(1).unwrap();
    assert_eq!(batch.words(), ["{0} points"]);
    assert_eq!(batch.language(), "de");
    first.render(&cache, "{0} points", &["5"]);
    assert!(first.take(12).is_none());
    assert_eq!(first.finish(&mut cache, batch, [Some("{0} Punkte")]), 1);
    assert_eq!(first.take(10).unwrap().words(), ["Save"]);
    assert_eq!(
        second.render(&cache, "{0} points", &["8"]).unwrap(),
        "8 Punkte"
    );
    assert!(second.take(10).is_none());
    assert!(!second.insert("de", "{0} points", "Punkte"));
    assert!(second.insert("de", "{0} points", "Punkte: {0}"));
    assert_eq!(
        second.render(&cache, "{0} points", &["8"]).unwrap(),
        "Punkte: 8"
    );
    second.select("en");
    assert_eq!(
        second.render(&cache, "{0} points", &["8"]).unwrap(),
        "8 points"
    );
    assert!(second.take(10).is_none());
}

#[test]
fn stale_replies_partial_failure_and_retry() {
    let mut cache = MemoryCache::default();
    let mut c = Catalog::new("en", "fr");
    c.render(&cache, "Open", &[]);
    let old = c.take(1).unwrap();
    c.select("es");
    c.select("fr");
    for word in ["Open", "Level {0}", "Save"] {
        c.render(&cache, word, &["42"]);
    }
    let new = c.take(3).unwrap();
    let rev = c.revision();
    assert_eq!(c.finish(&mut cache, old, [Some("stale")]), 0);
    assert_eq!(c.revision(), rev);
    assert_eq!(
        c.finish(&mut cache, new, [Some("Ouvrir"), Some("Niveau")]),
        1
    );
    assert_eq!(cache.get("fr", "Open"), Some("Ouvrir"));
    assert_eq!(cache.get("fr", "Level {0}"), None);
    assert_eq!(c.render(&cache, "Level {0}", &["7"]).unwrap(), "Level 7");
    assert_eq!(c.take(1).unwrap().words(), ["Level {0}"]);
}

#[cfg(feature = "bevy")]
#[test]
fn ecs_resource() {
    let mut world = bevy_ecs::world::World::new();
    world.insert_resource(Catalog::new("en", "fr"));
    assert_eq!(world.resource::<Catalog>().language(), "fr");
}
