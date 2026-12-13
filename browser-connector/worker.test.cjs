"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

const script = readFileSync(join(__dirname, "worker.js"), "utf8");
const manifest = JSON.parse(readFileSync(join(__dirname, "manifest.json"), "utf8"));
const flush = () => new Promise(resolve => setImmediate(resolve));
const plain = value => JSON.parse(JSON.stringify(value));

function event() {
    const listeners = [];
    return {
        addListener(listener) { listeners.push(listener); },
        emit(value) { listeners.forEach(listener => listener(value)); },
    };
}

function fixture(getAll = async () => [cookie()]) {
    const ports = [];
    const calls = [];
    const alarms = [];
    const chrome = {
        cookies: {
            async getAll(options) { calls.push(plain(options)); return getAll(options); },
        },
        runtime: {
            onInstalled: event(),
            onStartup: event(),
            connectNative(name) {
                assert.equal(name, "com.feedless_yt.cookies");
                const connection = { onMessage: event(), onDisconnect: event(), messages: [] };
                connection.postMessage = message => connection.messages.push(plain(message));
                ports.push(connection);
                return connection;
            },
        },
        alarms: {
            onAlarm: event(),
            async create(name, options) { alarms.push({ name, options: plain(options) }); },
        },
    };
    vm.runInNewContext(script, { chrome, TextEncoder });
    return { chrome, ports, calls, alarms };
}

function cookie(extra = {}) {
    return {
        domain: ".youtube.com", path: "/", name: "SAPISID", value: "synthetic",
        secure: true, httpOnly: false, hostOnly: false, session: true,
        storeId: "0", sameSite: "no_restriction", ...extra,
    };
}

async function request(f, id = 1, port = f.ports.at(-1)) {
    port.onMessage.emit({ type: "cookies", id });
    await flush();
    return port.messages.at(-1);
}

test("manifest identity matches the native allowed origin and permissions are YouTube-only", () => {
    const digest = createHash("sha256").update(Buffer.from(manifest.key, "base64")).digest("hex");
    const id = digest.slice(0, 32).replace(/[0-9a-f]/g, digit =>
        String.fromCharCode(97 + parseInt(digit, 16)));
    assert.equal(id, "imoohedgfdieiookldengoegnnhabmdh");
    assert.deepEqual(manifest.permissions, ["cookies", "nativeMessaging", "alarms"]);
    assert.deepEqual(manifest.host_permissions, ["https://*.youtube.com/*"]);
    assert.deepEqual(manifest.background, { service_worker: "worker.js" });
    assert.equal(manifest.content_scripts, undefined);
});

test("startup sends a versioned hello and requests no cookies until playback asks", () => {
    const f = fixture();
    assert.deepEqual(f.ports[0].messages, [{ type: "hello", version: 1 }]);
    assert.deepEqual(f.calls, []);
    assert.deepEqual(f.alarms, [{ name: "feedless-reconnect", options: { periodInMinutes: 0.5 } }]);
    f.chrome.runtime.onStartup.emit();
    f.chrome.runtime.onInstalled.emit();
    assert.equal(f.ports.length, 1);
});

test("each playback request fetches current cookies with matching request identity", async () => {
    let version = 0;
    const f = fixture(async () => [cookie({ value: `synthetic-${++version}` })]);
    const first = await request(f, 41);
    const second = await request(f, 42);
    assert.deepEqual(f.calls, [{ domain: "youtube.com" }, { domain: "youtube.com" }]);
    assert.equal(first.type, "cookies");
    assert.equal(first.id, 41);
    assert.equal(first.cookies[0].value, "synthetic-1");
    assert.equal(second.id, 42);
    assert.equal(second.cookies[0].value, "synthetic-2");
    assert.equal(first.cookies[0].storeId, undefined);
    assert.equal(first.cookies[0].sameSite, undefined);
});

test("snapshot preserves cookie scope and flags, excludes partitions and unrelated domains", async () => {
    const f = fixture(async () => [
        cookie(),
        cookie({ domain: "www.youtube.com", hostOnly: true, path: "/watch", httpOnly: true,
            session: false, expirationDate: 2000000000.75 }),
        cookie({ domain: "evil-youtube.com" }),
        cookie({ domain: "youtube.com.evil.test" }),
        cookie({ domain: ".google.com" }),
        cookie({ partitionKey: { topLevelSite: "https://youtube.com" } }),
    ]);
    const reply = await request(f);
    assert.equal(reply.cookies.length, 2);
    assert.deepEqual(reply.cookies[0], {
        domain: ".youtube.com", path: "/", name: "SAPISID", value: "synthetic",
        secure: true, httpOnly: false, hostOnly: false, session: true,
    });
    assert.deepEqual(reply.cookies[1], {
        domain: "www.youtube.com", path: "/watch", name: "SAPISID", value: "synthetic",
        secure: true, httpOnly: true, hostOnly: true, session: false, expirationDate: 2000000000,
    });
});

test("cookie API outages and malformed snapshots have distinct fixed errors", async () => {
    const unavailable = fixture(async () => {
        throw new Error("synthetic private browser diagnostic");
    });
    assert.deepEqual(await request(unavailable, 2), {
        type: "error", id: 2, code: "cookies_unavailable",
    });
    for (const getAll of [
        async () => [cookie({ session: false, expirationDate: NaN })],
        async () => [cookie({ session: false })],
        async () => undefined,
    ]) {
        const f = fixture(getAll);
        assert.deepEqual(await request(f, 2), { type: "error", id: 2, code: "invalid_response" });
    }
});

test("cookie snapshots enforce count and encoded byte limits as invalid data", async () => {
    for (const cookies of [
        Array.from({ length: 1025 }, () => cookie()),
        Array.from({ length: 30 }, () => cookie({ value: "ü".repeat(9000) })),
    ]) {
        const f = fixture(async () => cookies);
        assert.deepEqual(await request(f), { type: "error", id: 1, code: "invalid_response" });
    }
});

test("unexpected messages cannot trigger cookie reads", () => {
    const f = fixture();
    const port = f.ports[0];
    for (const message of [null, {}, { type: "other", id: 1 }, { type: "cookies", id: 0 },
        { type: "cookies", id: -1 }, { type: "cookies", id: 0.5 },
        { type: "cookies", id: Number.MAX_SAFE_INTEGER + 1 },
        { type: "cookies", id: 1, domain: "example.com" }]) {
        port.onMessage.emit(message);
    }
    assert.equal(f.calls.length, 0);
});

test("a replacement after cancellation performs its own fresh read after the previous settles", async () => {
    for (const rejectFirst of [false, true]) {
        let finish;
        let fail;
        let calls = 0;
        const f = fixture(() => ++calls === 1 ? new Promise((resolve, reject) => {
            finish = resolve; fail = reject;
        }) : Promise.resolve([cookie({ value: "replacement-synthetic" })]));
        const port = f.ports[0];
        port.onMessage.emit({ type: "cookies", id: 1 });
        // native cancellation stops waiting for 1 and sends 2 on the same port.
        port.onMessage.emit({ type: "cookies", id: 2 });
        await flush();
        assert.equal(f.calls.length, 1);
        if (rejectFirst) fail(new Error("cancelled synthetic read"));
        else finish([cookie({ value: "cancelled-synthetic" })]);
        await flush();
        assert.equal(f.calls.length, 2);
        assert.equal(port.messages.at(-1).id, 2);
        assert.equal(port.messages.at(-1).cookies[0].value, "replacement-synthetic");
    }
});

test("multiple cancelled replacements keep one latest pending read", async () => {
    const finishes = [];
    const f = fixture(() => new Promise(resolve => finishes.push(resolve)));
    const port = f.ports[0];
    for (const id of [1, 2, 3, 4]) port.onMessage.emit({ type: "cookies", id });
    await flush();
    assert.equal(f.calls.length, 1);
    finishes[0]([cookie({ value: "cancelled-synthetic" })]);
    await flush();
    assert.equal(f.calls.length, 2);
    finishes[1]([cookie({ value: "latest-synthetic" })]);
    await flush();
    assert.deepEqual(port.messages.filter(message => message.type === "cookies").map(message => message.id), [1, 4]);
    assert.equal(port.messages.at(-1).cookies[0].value, "latest-synthetic");
});

test("native disconnect reconnects on alarm without duplicate active ports", () => {
    const f = fixture();
    f.chrome.alarms.onAlarm.emit({ name: "feedless-reconnect" });
    assert.equal(f.ports.length, 1);
    f.ports[0].onDisconnect.emit();
    f.chrome.alarms.onAlarm.emit({ name: "unrelated" });
    assert.equal(f.ports.length, 1);
    f.chrome.alarms.onAlarm.emit({ name: "feedless-reconnect" });
    assert.equal(f.ports.length, 2);
    assert.deepEqual(f.ports[1].messages, [{ type: "hello", version: 1 }]);
});

test("a late disconnected-profile response cannot leak into a new host connection", async () => {
    let finishOld;
    let count = 0;
    const f = fixture(() => ++count === 1 ? new Promise(resolve => { finishOld = resolve; })
        : Promise.resolve([cookie({ value: "new-synthetic-session" })]));
    const old = f.ports[0];
    old.onMessage.emit({ type: "cookies", id: 1 });
    old.onMessage.emit({ type: "cookies", id: 2 });
    await flush();
    old.onDisconnect.emit();
    f.chrome.alarms.onAlarm.emit({ name: "feedless-reconnect" });
    await flush();
    const current = f.ports[1];
    const reply = await request(f, 2, current);
    assert.equal(reply.cookies[0].value, "new-synthetic-session");
    finishOld([cookie({ value: "old-synthetic-session" })]);
    await flush();
    assert.equal(old.messages.length, 1);
    assert.equal(current.messages.length, 2);
    assert.equal(f.calls.length, 2);
});

// appended wave-2 cross-language constant checks: worker.js literals must
// equal the Rust definitions parsed as text from protocol.rs / cache.rs.
const rustPath = (...parts) => join(__dirname, "..", "src", ...parts);

function rustConst(text, name) {
    const match = new RegExp(`${name}\\s*:\\s*(?:&str|usize)\\s*=\\s*([^;]+);`).exec(text);
    assert.ok(match, `missing Rust constant ${name}`);
    return match[1].trim();
}

function jsConst(text, name) {
    const match = new RegExp(`const ${name}\\s*=\\s*([^;]+);`).exec(text);
    assert.ok(match, `missing JS constant ${name}`);
    return match[1].trim();
}

function rustString(text, name) {
    const raw = rustConst(text, name);
    const match = /^"([^"]*)"$/.exec(raw);
    assert.ok(match, `Rust constant ${name} is not a string literal: ${raw}`);
    return match[1];
}

function jsString(text, name) {
    const raw = jsConst(text, name);
    const match = /^"([^"]*)"$/.exec(raw);
    assert.ok(match, `JS constant ${name} is not a string literal: ${raw}`);
    return match[1];
}

function rustNumber(text, name) {
    const raw = rustConst(text, name);
    const value = Function(`return (${raw.replace(/_/g, "")})`)();
    assert.ok(Number.isSafeInteger(value), `Rust constant ${name} is not an integer: ${raw}`);
    return value;
}

function jsNumber(text, name) {
    const raw = jsConst(text, name);
    const value = Function(`return (${raw})`)();
    assert.ok(Number.isSafeInteger(value), `JS constant ${name} is not an integer: ${raw}`);
    return value;
}

test("worker host and limits mirror cookie_bridge/protocol.rs", () => {
    const protocol = readFileSync(rustPath("cookies", "bridge", "protocol.rs"), "utf8");
    assert.equal(jsString(script, "HOST"), rustString(protocol, "HOST_NAME"));
    assert.equal(jsNumber(script, "COOKIE_LIMIT"), rustNumber(protocol, "COOKIE_COUNT_LIMIT"));
    assert.equal(jsNumber(script, "MESSAGE_LIMIT"), rustNumber(protocol, "MESSAGE_LIMIT"));
});

test("cookie cache size limit mirrors the worker message limit", () => {
    const cache = readFileSync(rustPath("cookies", "cache.rs"), "utf8");
    assert.equal(rustNumber(cache, "COOKIE_LIMIT"), jsNumber(script, "MESSAGE_LIMIT"));
});
