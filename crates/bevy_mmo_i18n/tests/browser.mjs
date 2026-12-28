import {test} from "node:test";
import assert from "node:assert/strict";
import {Catalog, MemoryCache, format, language, template, compatible} from "../web/i18n.js";

test("preference order and explicit script", () => {
    for (const [tag, expected] of [["en_GB","en"],["ES-mx","es"],["zh-TW","zh-Hant"],["zh-Hans-TW","zh"],["zh-Hant-CN","zh-Hant"]])
        assert.equal(language([null,"", "und", "!", tag, "fr"]), expected);
});
test("only templates enter the queue", () => {
    const {source,args} = template("42 coins in 5 days", /\d+/g);
    const cache = new MemoryCache();
    const c = new Catalog("en","es",cache);
    assert.equal(c.render(source,args), "42 coins in 5 days");
    c.render(source,["3","7"]);
    const b = c.take(3);
    assert.deepEqual(b.words,["{0} coins in {1} days"]);
    assert.equal(c.finish(b,["En {1} días: {0} monedas"]),1);
    const second = new Catalog("en","es",cache);
    assert.equal(second.render(source,["10","8"]),"En 8 días: 10 monedas");
    assert.equal(second.queued,0);
    assert.ok(second.insert("es",source,"{0} monedas en {1} días"));
    assert.equal(second.render(source,args),"42 monedas en 5 días");
    assert.equal(format("{1}: {0}",["{1}", "A"]),"A: {1}");
    assert.equal(compatible("{0}", "{0}{0}"), false);
    assert.equal(compatible("{0}", "{00}"), false);
    assert.equal(format("{3}",[]),undefined);
});
test("capacity, stale replies, misses and retry", () => {
    const c = new Catalog("en","de");
    c.render("Play");
    const stale = c.take(1);
    c.select("es");
    c.select("de");
    for (const s of ["Play","Pause","Quit"]) c.render(s);
    const b = c.take(20,9);
    assert.deepEqual(b.words,["Play","Pause"]);
    assert.equal(c.finish(stale,["obsolete"]),0);
    assert.equal(c.take(8),undefined);
    assert.equal(c.finish(b,["Spielen"]),1);
    assert.equal(c.failed,1);
    c.finish(c.take(1),[""]);
    assert.equal(c.render("Quit"),"");
    assert.equal(c.render("Pause"),"Pause");
    assert.equal(c.queued,0);
    c.retry();
    c.render("Pause");
    assert.equal(c.queued,1);
    assert.equal(c.render("Play"),"Spielen");
});
