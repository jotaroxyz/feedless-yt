"use strict";
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const html = fs.readFileSync(`${__dirname}/player.html`, "utf8");
const sandbox = { module: { exports: {} } };
vm.runInNewContext(html.match(/<script>([\s\S]*?)<\/script>/)[1], sandbox);
const { pairedTransport, formatTime, clampVolumePercent, initialQualityIndex } = sandbox.module.exports;

class Media {
    constructor() {
        this.listeners = new Map();
        this.children = [];
        this.paused = true;
        this.seeking = false;
        this.ended = false;
        this.readyState = 4;
        this.currentTime = 0;
        this.volume = 1;
        this.muted = false;
        this.playbackRate = 1;
        this.plays = 0;
    }
    appendChild(child) { this.children.push(child); }
    addEventListener(name, handler) {
        if (!this.listeners.has(name)) this.listeners.set(name, []);
        this.listeners.get(name).push(handler);
    }
    removeEventListener(name, handler) {
        const handlers = this.listeners.get(name) || [];
        this.listeners.set(name, handlers.filter(item => item !== handler));
    }
    emit(name) {
        for (const handler of this.listeners.get(name) || []) handler();
    }
    play() {
        this.plays++;
        this.paused = false;
        queueMicrotask(() => this.emit("play"));
        return this.pending || (this.reject ? Promise.reject(new Error("synthetic")) : Promise.resolve());
    }
    pause() {
        if (this.paused) return;
        this.paused = true;
        queueMicrotask(() => this.emit("pause"));
    }
}
const flush = () => new Promise(resolve => setImmediate(resolve));
function setup(paired = true) {
    const video = new Media();
    const audio = paired ? new Media() : null;
    const messages = [];
    const transport = pairedTransport(video, audio, message => messages.push(message));
    return { video, audio, messages, transport };
}

class El {
    constructor() {
        this.listeners = new Map();
        this.attrs = {};
        this.children = [];
        this.track = { mode: "disabled" };
        this.textContent = "";
        this.classes = new Set();
        this.classList = {
            add: className => this.classes.add(className),
            remove: className => this.classes.delete(className),
            toggle: (className, force) => (force ? this.classes.add(className) : this.classes.delete(className)),
            contains: className => this.classes.has(className)
        };
        this.style = { props: {}, setProperty(name, value) { this.props[name] = value; } };
        this.value = "";
        this.hidden = false;
    }
    addEventListener(name, handler) {
        if (!this.listeners.has(name)) this.listeners.set(name, []);
        this.listeners.get(name).push(handler);
    }
    emit(name, event = {}) {
        for (const handler of this.listeners.get(name) || []) handler(event);
    }
    setAttribute(name, value) { this.attrs[name] = value; }
    appendChild(child) { this.children.push(child); }
    focus() {}
    blur() { this.blurred = true; }
}

test("formatTime renders m:ss and h:mm:ss", () => {
    assert.equal(formatTime(0), "0:00");
    assert.equal(formatTime(65), "1:05");
    assert.equal(formatTime(3599), "59:59");
    assert.equal(formatTime(3600), "1:00:00");
    assert.equal(formatTime(3661.9), "1:01:01");
    assert.equal(formatTime(NaN), "0:00");
    assert.equal(formatTime(-5), "0:00");
    assert.equal(clampVolumePercent(42.4), 42);
    assert.equal(clampVolumePercent(-3), 0);
    assert.equal(clampVolumePercent(140), 100);
    assert.equal(clampVolumePercent(NaN), 100);
    assert.equal(initialQualityIndex(3, 2), 2);
    assert.equal(initialQualityIndex(3, 3), 0);
    assert.equal(initialQualityIndex(3, -1), 0);
    assert.equal(initialQualityIndex(3, 1.5), 0);
});

test("native play and pause control both streams and mirror sound/rate", async () => {
    const { video, audio, messages } = setup();
    await video.play();
    await flush();
    assert.equal(audio.paused, false);
    video.volume = 0.3;
    video.muted = true;
    video.playbackRate = 1.5;
    video.emit("volumechange");
    video.emit("ratechange");
    assert.equal(audio.volume, 0.3);
    assert.equal(audio.muted, true);
    assert.equal(audio.playbackRate, 1.5);
    video.pause();
    await flush();
    assert.equal(audio.paused, true);
    assert.deepEqual(messages, []);
});

test("a user pause survives an outstanding audio play promise", async () => {
    const { video, audio, messages } = setup();
    let resolve;
    audio.pending = new Promise(done => { resolve = done; });
    await video.play();
    await flush();
    video.pause();
    await flush();
    audio.paused = false;
    resolve();
    await flush();
    assert.equal(video.paused, true);
    assert.equal(audio.paused, true);
    audio.emit("canplay");
    await flush();
    assert.equal(video.paused, true);
    assert.deepEqual(messages, []);
});

test("popup pause holds both streams and resumes only a wanted stream", async () => {
    const { video, audio, messages, transport } = setup();
    await video.play();
    await flush();
    assert.equal(audio.paused, false);
    transport.setPopupPaused(true);
    await flush();
    assert.equal(video.paused, true);
    assert.equal(audio.paused, true);
    video.paused = false;
    audio.paused = false;
    video.emit("canplay");
    await flush();
    assert.equal(video.paused, true);
    assert.equal(audio.paused, true);
    transport.setPopupPaused(false);
    await flush();
    assert.equal(video.paused, false);
    assert.equal(audio.paused, false);
    video.pause();
    await flush();
    transport.setPopupPaused(true);
    transport.setPopupPaused(false);
    await flush();
    assert.equal(video.paused, true);
    assert.equal(audio.paused, true);
    assert.deepEqual(messages, []);
});

test("seek while paused stays paused; a playing seek resumes only after both are ready", async () => {
    const { video, audio } = setup();
    video.currentTime = 20;
    video.seeking = true;
    video.emit("seeking");
    assert.equal(audio.currentTime, 20);
    video.seeking = false;
    video.emit("seeked");
    await flush();
    assert.equal(video.paused, true);
    assert.equal(audio.paused, true);
    await video.play();
    await flush();
    video.currentTime = 40;
    video.seeking = true;
    audio.seeking = true;
    video.emit("seeking");
    await flush();
    assert.equal(audio.currentTime, 40);
    assert.equal(audio.paused, true);
    video.seeking = false;
    video.emit("seeked");
    await flush();
    assert.equal(video.paused, true);
    audio.seeking = false;
    audio.emit("seeked");
    await flush();
    assert.equal(video.paused, false);
    assert.equal(audio.paused, false);
});

test("buffering freezes both tracks without periodic restart loops", async () => {
    const { video, audio, transport } = setup();
    await video.play();
    await flush();
    audio.readyState = 2;
    audio.emit("waiting");
    await flush();
    const plays = [video.plays, audio.plays];
    for (let i = 0; i < 10; i++) transport.tick();
    await flush();
    assert.equal(video.paused, true);
    assert.equal(audio.paused, true);
    assert.deepEqual([video.plays, audio.plays], plays);
    audio.readyState = 4;
    audio.emit("canplay");
    await flush();
    assert.equal(video.paused, false);
    assert.equal(audio.paused, false);
    video.readyState = 2;
    video.emit("waiting");
    await flush();
    assert.equal(audio.paused, true);
    video.readyState = 4;
    video.emit("canplay");
    await flush();
    assert.equal(audio.paused, false);
});

test("play rejection reports one fixed error and stops retrying", async () => {
    const { video, audio, transport, messages } = setup();
    audio.reject = true;
    await video.play();
    await flush();
    assert.deepEqual(messages, ["feedless:playback-error"]);
    assert.equal(video.paused, true);
    assert.equal(audio.paused, true);
    const plays = [video.plays, audio.plays];
    audio.emit("canplay");
    video.emit("error");
    transport.tick();
    await flush();
    assert.deepEqual([video.plays, audio.plays], plays);
    assert.equal(messages.length, 1);
});

test("canceled play rejection after a user pause is harmless", async () => {
    const { video, audio, messages } = setup();
    let reject;
    audio.pending = new Promise((_, fail) => { reject = fail; });
    await video.play();
    await flush();
    video.pause();
    await flush();
    reject(new Error("aborted"));
    await flush();
    assert.deepEqual(messages, []);
    assert.equal(audio.paused, true);
});

test("drift correction follows video only during playback, and end stops both", async () => {
    const { video, audio, transport } = setup();
    await video.play();
    await flush();
    video.currentTime = 8;
    audio.currentTime = 7;
    transport.tick();
    assert.equal(audio.currentTime, 8);
    audio.currentTime = 7.9;
    transport.tick();
    assert.equal(audio.currentTime, 7.9);
    video.ended = true;
    video.emit("ended");
    await flush();
    audio.emit("canplay");
    await flush();
    assert.equal(audio.paused, true);
    assert.equal(video.paused, true);
});

test("page controls seek, switch quality, and forward fullscreen/F5 without reloading", async () => {
    const video = new Media();
    const audio = new Media();
    const events = new Map();
    const els = {};
    for (const id of ["stage", "controls", "toggle", "seek", "time", "quality", "audioBtn", "subtitlesBtn", "speedBtn", "menu", "fullscreenBtn", "volume", "volumeBtn", "popupDim"]) {
        els[id] = new El();
    }
    els.menu.hidden = true;
    const messages = [];
    const page = {
        document: {
            body: new El(),
            getElementById: id => ({ video, audio, ...els })[id],
            createElement: () => new El()
        },
        window: {
            ipc: { postMessage: message => messages.push(message) },
            addEventListener: (name, handler) => events.set(name, handler)
        },
        fetch: async () => ({
            ok: true,
            json: async () => ({
                audio: true,
                startSeconds: 42,
                background: "#112233",
                volume: 0.4,
                defaultQuality: 1,
                qualities: [
                    { label: "1080p", source: "video" },
                    { label: "720p", source: "video1" }
                ],
                audioTracks: [
                    { label: "English (Original)", source: "audio" },
                    { label: "Hindi", source: "audio1" }
                ],
                subtitles: [
                    { label: "English", srclang: "en", source: "subtitle0" }
                ]
            })
        }),
        AbortSignal,
        setInterval: () => 1,
        clearInterval() {},
        setTimeout: () => 1,
        clearTimeout() {}
    };
    vm.runInNewContext(html.match(/<script>([\s\S]*?)<\/script>/)[1], page);
    await flush();
    assert.equal(video.src, "video1");
    assert.equal(audio.src, "audio");
    assert.equal(els.stage.style.background, "#112233");
    assert.equal(video.volume, 0.4);
    assert.equal(audio.volume, 0.4);
    assert.equal(els.volume.value, "40");
    assert.equal(els.quality.textContent, "720p");
    assert.equal(els.quality.hidden, false);
    assert.equal(els.toggle.disabled, true);
    assert.ok(els.toggle.innerHTML.includes("spin"));
    assert.deepEqual(els.menu.children.map(item => item.textContent), ["1080p", "720p"]);
    for (const item of [video, audio]) {
        item.readyState = 1;
        item.emit("loadedmetadata");
        assert.equal(item.currentTime, 42);
    }
    video.currentTime = 47;
    video.duration = 100;
    video.paused = false;
    video.emit("timeupdate");
    assert.equal(els.time.textContent, "0:47 / 1:40");
    video.currentTime = 48;
    video.emit("timeupdate");
    assert.deepEqual(messages, ["feedless:progress:47:100:1"]);
    video.paused = true;
    video.emit("pause");
    assert.equal(messages.at(-1), "feedless:progress:48:100:0");
    video.paused = false;
    video.readyState = 4;
    audio.readyState = 4;
    video.emit("play");
    assert.equal(messages.at(-1), "feedless:progress:48:100:1");
    els.seek.value = "30";
    els.seek.emit("input");
    assert.equal(els.time.textContent, "0:30 / 1:40");
    els.seek.emit("change");
    assert.equal(video.currentTime, 30);
    els.volume.value = "70";
    els.volume.emit("input");
    assert.equal(video.volume, 0.7);
    assert.equal(audio.volume, 0.7);
    assert.equal(messages.includes("feedless:volume:70"), false);
    els.volume.emit("change");
    assert.equal(messages.at(-1), "feedless:volume:70");
    els.volumeBtn.emit("click");
    assert.equal(video.volume, 0);
    assert.equal(els.volume.value, "0");
    assert.equal(messages.at(-1), "feedless:volume:0");
    els.volumeBtn.emit("click");
    assert.equal(video.volume, 0.7);
    assert.equal(messages.at(-1), "feedless:volume:70");
    els.volume.emit("pointerdown");
    els.volume.value = "55";
    els.volume.emit("input");
    els.volume.emit("change");
    assert.equal(video.volume, 0.55);
    assert.equal(els.volume.blurred, true);
    assert.equal(messages.at(-1), "feedless:volume:55");
    els.volume.blurred = false;
    els.volume.value = "60";
    els.volume.emit("input");
    els.volume.emit("change");
    assert.equal(video.volume, 0.6);
    assert.equal(els.volume.blurred, false);
    assert.equal(messages.at(-1), "feedless:volume:60");
    els.volumeBtn.emit("pointerdown");
    els.volumeBtn.emit("click");
    assert.equal(video.volume, 0);
    assert.equal(els.volumeBtn.blurred, true);
    video.readyState = 4;
    audio.readyState = 4;
    await video.play();
    await flush();
    const plays = video.plays;
    video.currentTime = 33;
    els.menu.children[0].emit("click");
    assert.equal(video.src, "video");
    assert.equal(els.quality.textContent, "1080p");
    video.emit("loadedmetadata");
    assert.equal(video.currentTime, 33);
    video.emit("seeked");
    await flush();
    assert.ok(video.plays > plays);
    assert.equal(video.paused, false);
    els.menu.children[1].emit("click");
    assert.equal(video.src, "video1");
    video.emit("error");
    assert.equal(video.src, "video");
    assert.equal(els.quality.textContent, "1080p");
    video.currentTime = 0;
    video.emit("loadedmetadata");
    assert.equal(video.currentTime, 33);
    assert.equal(messages.includes("feedless:playback-error"), false);
    video.emit("waiting");
    await flush();
    assert.equal(els.toggle.disabled, true);
    assert.ok(els.toggle.innerHTML.includes("spin"));
    els.toggle.emit("click");
    await flush();
    assert.equal(video.paused, true);
    video.emit("canplay");
    audio.emit("canplay");
    await flush();
    assert.equal(els.toggle.disabled, false);
    assert.equal(video.paused, false);
    els.toggle.emit("click");
    await flush();
    assert.equal(video.paused, true);
    assert.equal(audio.paused, true);
    els.fullscreenBtn.emit("click");
    assert.equal(els.stage.classes.has("fullscreen"), true);
    let prevented = 0;
    let stopped = 0;
    const key = (value, { repeat = false, altKey = false, target = {} } = {}) => events.get("keydown")({
        key: value, repeat, altKey, target,
        preventDefault() { prevented++; },
        stopImmediatePropagation() { stopped++; }
    });
    key("Enter", { altKey: true });
    key("Enter", { altKey: true });
    key("Escape");
    key("F5");
    key("F5", { repeat: true });
    key("ArrowRight");
    assert.equal(video.currentTime, 38);
    key("ArrowRight", { target: els.volume });
    assert.equal(video.currentTime, 38);
    key(" ", { target: { tagName: "BUTTON" } });
    assert.equal(video.paused, true);
    key(" ");
    await flush();
    assert.equal(video.paused, false);
    key("ArrowLeft");
    assert.equal(video.currentTime, 33);
    audio.emit("waiting");
    assert.equal(els.toggle.disabled, true);
    audio.emit("canplay");
    assert.equal(els.toggle.disabled, false);
    video.emit("waiting");
    assert.equal(els.toggle.disabled, true);
    video.ended = true;
    video.emit("ended");
    assert.equal(els.toggle.disabled, false);
    video.ended = false;
    assert.equal(typeof page.window.feedlessSetFullscreen, "function");
    page.window.feedlessSetFullscreen(true);
    assert.deepEqual(messages.filter(message => message.startsWith("feedless:fullscreen")), [
        "feedless:fullscreen:true", "feedless:fullscreen:false",
        "feedless:fullscreen:true", "feedless:fullscreen:false",
        "feedless:fullscreen:true"
    ]);
    assert.equal(messages.filter(message => message === "feedless:refresh-feed").length, 1);
    assert.equal(prevented, 8);
    assert.equal(stopped, 2);
    page.window.feedlessSetPopupPaused(true);
    await flush();
    assert.equal(video.paused, true);
    assert.equal(audio.paused, true);
    assert.equal(els.popupDim.style.opacity, "1");
    assert.equal(els.stage.style.pointerEvents, "none");
    const count = prefix => messages.filter(message => message.startsWith(prefix)).length;
    const paused = [count("feedless:fullscreen"), count("feedless:refresh-feed")];
    key("F5");
    key("Enter", { altKey: true });
    assert.deepEqual([count("feedless:fullscreen"), count("feedless:refresh-feed")], paused);
    assert.equal(els.stage.classes.has("fullscreen"), true);
    page.window.feedlessSetPopupPaused(false);
    assert.equal(els.popupDim.style.opacity, "0");
    assert.equal(els.stage.style.pointerEvents, "");
    key("F5");
    key("Enter", { altKey: true });
    assert.deepEqual(
        [count("feedless:fullscreen"), count("feedless:refresh-feed")],
        [paused[0] + 1, paused[1] + 1]
    );
    assert.equal(els.stage.classes.has("fullscreen"), false);
});

test("held transport ignores media errors until released", async () => {
    const { video, messages, transport } = setup();
    transport.hold(true);
    video.emit("error");
    await flush();
    assert.deepEqual(messages, []);
    transport.hold(false);
    video.emit("error");
    await flush();
    assert.deepEqual(messages, ["feedless:playback-error"]);
});

test("combined video works without a separate audio track", async () => {
    const { video, messages } = setup(false);
    await video.play();
    await flush();
    assert.equal(video.paused, false);
    video.pause();
    await flush();
    assert.deepEqual(messages, []);
});

function mountPage(media, { fetchError = false } = {}) {
    const video = new Media();
    const audio = new Media();
    const events = new Map();
    const els = {};
    for (const id of ["stage", "controls", "toggle", "seek", "time", "quality", "audioBtn", "subtitlesBtn", "speedBtn", "menu", "fullscreenBtn", "volume", "volumeBtn", "popupDim"]) {
        els[id] = new El();
    }
    els.menu.hidden = true;
    const messages = [];
    const timers = new Map();
    let timerId = 0;
    let now = 0;
    const doc = {
        body: new El(),
        activeElement: null,
        getElementById: id => ({ video, audio, ...els })[id],
        createElement: () => wire(new El())
    };
    doc.activeElement = doc.body;
    function focusElement(el) {
        if (doc.activeElement === el) return;
        if (doc.activeElement && doc.activeElement !== doc.body) {
            const previous = doc.activeElement;
            doc.activeElement = doc.body;
            els.controls.emit("focusout", { target: previous });
        }
        doc.activeElement = el;
        els.controls.emit("focusin", { target: el });
    }
    function blurElement(el) {
        el.blurred = true;
        if (doc.activeElement !== el) return;
        doc.activeElement = doc.body;
        els.controls.emit("focusout", { target: el });
    }
    function wire(el) {
        el.focus = () => focusElement(el);
        el.blur = () => blurElement(el);
        return el;
    }
    for (const el of Object.values(els)) wire(el);
    function setTimer(handler, delay) {
        const id = ++timerId;
        timers.set(id, { at: now + delay, handler });
        return id;
    }
    function clearTimer(id) { timers.delete(id); }
    function advance(ms) {
        now += ms;
        for (const [id, timer] of [...timers]) {
            if (timer.at <= now) {
                timers.delete(id);
                timer.handler();
            }
        }
    }
    const page = {
        document: doc,
        window: {
            ipc: { postMessage: message => messages.push(message) },
            addEventListener: (name, handler) => events.set(name, handler)
        },
        fetch: async () => {
            if (fetchError) throw new Error("offline");
            return { ok: true, json: async () => media };
        },
        AbortSignal,
        setInterval: () => 1,
        clearInterval() {},
        setTimeout: setTimer,
        clearTimeout: clearTimer
    };
    vm.runInNewContext(html.match(/<script>([\s\S]*?)<\/script>/)[1], page);
    return { video, audio, els, messages, events, page, advance, timers };
}

function baseMedia(overrides = {}) {
    return {
        audio: true,
        startSeconds: 0,
        background: "#000000",
        volume: 1,
        defaultQuality: 0,
        qualities: [
            { label: "1080p", source: "video" },
            { label: "720p", source: "video1" }
        ],
        audioTracks: [
            { label: "English (Original)", source: "audio" },
            { label: "Hindi (auto-dubbed)", source: "audio1" }
        ],
        subtitles: [
            { label: "English", srclang: "en", source: "subtitle0" },
            { label: "Hindi", srclang: "hi", source: "subtitle1" }
        ],
        ...overrides
    };
}

test("shared menus switch, close, and hide when not useful", async () => {
    const { video, els, page, events } = mountPage(baseMedia());
    await flush();
    assert.equal(els.quality.hidden, false);
    assert.equal(els.audioBtn.hidden, false);
    assert.equal(els.subtitlesBtn.hidden, false);
    assert.equal(els.speedBtn.hidden, false);
    assert.equal(els.audioBtn.textContent, "English (Original)");
    assert.equal(els.speedBtn.textContent, "1x");
    assert.equal(els.menu.hidden, true);
    els.quality.emit("click");
    assert.equal(els.menu.hidden, false);
    assert.equal(els.quality.attrs["aria-expanded"], "true");
    assert.deepEqual(els.menu.children.map(item => item.textContent), ["1080p", "720p"]);
    els.quality.emit("click");
    assert.equal(els.menu.hidden, true);
    assert.equal(els.quality.attrs["aria-expanded"], "false");
    els.audioBtn.emit("click");
    assert.equal(els.audioBtn.attrs["aria-expanded"], "true");
    assert.deepEqual(els.menu.children.map(item => item.textContent), ["English (Original)", "Hindi (auto-dubbed)"]);
    els.subtitlesBtn.emit("click");
    assert.equal(els.audioBtn.attrs["aria-expanded"], "false");
    assert.equal(els.subtitlesBtn.attrs["aria-expanded"], "true");
    assert.deepEqual(els.menu.children.map(item => item.textContent), ["Off", "English", "Hindi"]);
    let prevented = 0;
    events.get("keydown")({
        key: "Escape",
        preventDefault() { prevented++; }
    });
    assert.equal(prevented, 1);
    assert.equal(els.menu.hidden, true);
    assert.equal(els.subtitlesBtn.attrs["aria-expanded"], "false");
    els.audioBtn.emit("click");
    video.emit("click");
    assert.equal(els.menu.hidden, true);
    assert.equal(els.audioBtn.attrs["aria-expanded"], "false");
    assert.equal(video.paused, true);
    const minimal = mountPage(baseMedia({
        qualities: [{ label: "720p", source: "video" }],
        audioTracks: [{ label: "English (Original)", source: "audio" }],
        subtitles: []
    }));
    await flush();
    assert.equal(minimal.els.quality.hidden, true);
    assert.equal(minimal.els.audioBtn.hidden, true);
    assert.equal(minimal.els.subtitlesBtn.hidden, true);
    assert.equal(minimal.els.speedBtn.hidden, false);
});

test("controls fade after pointer menu selections while keyboard focus keeps them visible", async () => {
    for (const [button, item] of [["subtitlesBtn", 2], ["speedBtn", 4], ["quality", 1]]) {
        const { video, audio, els, events, advance, page } = mountPage(baseMedia());
        await flush();
        video.emit("canplay");
        audio.emit("canplay");
        video.paused = false;
        events.get("pointerdown")();
        els[button].focus();
        els[button].emit("click");
        const choice = els.menu.children[item];
        choice.focus();
        choice.emit("click");
        assert.equal(els.menu.hidden, true);
        assert.equal(page.document.activeElement, page.document.body);
        advance(1499);
        assert.equal(els.controls.classes.has("hidden"), false);
        advance(1);
        assert.equal(els.controls.classes.has("hidden"), true);
    }
    const { video, audio, els, events, advance, page } = mountPage(baseMedia());
    await flush();
    video.emit("canplay");
    audio.emit("canplay");
    video.paused = false;
    events.get("keydown")({ key: "Tab" });
    els.speedBtn.focus();
    els.speedBtn.emit("click");
    const choice = els.menu.children[4];
    choice.focus();
    choice.emit("click");
    assert.equal(page.document.activeElement, els.speedBtn);
    advance(5000);
    assert.equal(els.controls.classes.has("hidden"), false);
});

test("speed applies to both streams and survives quality and audio switches", async () => {
    const { video, audio, els } = mountPage(baseMedia());
    await flush();
    assert.equal(video.src, "video");
    assert.equal(audio.src, "audio");
    els.speedBtn.emit("click");
    assert.deepEqual(els.menu.children.map(item => item.textContent), ["0.5x", "0.75x", "1x", "1.25x", "1.5x", "1.75x", "2x"]);
    assert.equal(els.menu.children[2].attrs["aria-current"], "true");
    els.menu.children[4].emit("click");
    assert.equal(video.playbackRate, 1.5);
    assert.equal(audio.playbackRate, 1.5);
    assert.equal(els.speedBtn.textContent, "1.5x");
    assert.equal(els.menu.hidden, true);
    assert.equal(els.speedBtn.attrs["aria-expanded"], "false");
    video.currentTime = 20;
    els.quality.emit("click");
    els.menu.children[1].emit("click");
    assert.equal(video.src, "video1");
    assert.equal(els.quality.textContent, "720p");
    video.emit("loadedmetadata");
    video.emit("seeked");
    await flush();
    assert.equal(video.playbackRate, 1.5);
    assert.equal(audio.playbackRate, 1.5);
    assert.equal(audio.src, "audio");
    video.currentTime = 33;
    video.readyState = 4;
    audio.readyState = 4;
    video.paused = false;
    els.audioBtn.emit("click");
    els.menu.children[1].emit("click");
    assert.equal(els.audioBtn.textContent, "Hindi (auto-dubbed)");
    assert.equal(audio.src, "audio1");
    audio.emit("loadedmetadata");
    assert.equal(audio.currentTime, 33);
    assert.equal(audio.playbackRate, 1.5);
    audio.emit("seeked");
    await flush();
    assert.equal(video.src, "video1");
    assert.equal(video.playbackRate, 1.5);
    assert.equal(audio.playbackRate, 1.5);
    assert.equal(video.paused, false);
    assert.equal(audio.paused, false);
});

test("audio switch errors roll back to the previous track", async () => {
    const { video, audio, els, messages } = mountPage(baseMedia());
    await flush();
    video.currentTime = 15;
    els.audioBtn.emit("click");
    els.menu.children[1].emit("click");
    assert.equal(audio.src, "audio1");
    audio.emit("error");
    assert.equal(audio.src, "audio");
    assert.equal(els.audioBtn.textContent, "English (Original)");
    audio.currentTime = 0;
    audio.emit("loadedmetadata");
    assert.equal(audio.currentTime, 15);
    await flush();
    assert.deepEqual(messages.filter(message => message === "feedless:playback-error"), []);
});

test("subtitle tracks start disabled, follow the menu, and survive quality switches", async () => {
    const { video, els, messages } = mountPage(baseMedia());
    await flush();
    assert.equal(video.children.length, 2);
    const [english, hindi] = video.children;
    assert.equal(english.kind, "subtitles");
    assert.equal(english.label, "English");
    assert.equal(english.srclang, "en");
    assert.equal(english.src, "subtitle0");
    assert.equal(english.attrs.kind, "subtitles");
    assert.equal(english.attrs.src, "subtitle0");
    assert.equal(english.track.mode, "disabled");
    assert.equal(hindi.track.mode, "disabled");
    els.subtitlesBtn.emit("click");
    assert.deepEqual(els.menu.children.map(item => item.textContent), ["Off", "English", "Hindi"]);
    assert.equal(els.menu.children[0].attrs["aria-current"], "true");
    els.menu.children[2].emit("click");
    assert.equal(english.track.mode, "disabled");
    assert.equal(hindi.track.mode, "showing");
    assert.equal(els.menu.hidden, true);
    assert.equal(els.subtitlesBtn.attrs["aria-expanded"], "false");
    video.currentTime = 10;
    els.quality.emit("click");
    els.menu.children[1].emit("click");
    video.emit("loadedmetadata");
    video.emit("seeked");
    await flush();
    assert.equal(video.children.length, 2);
    assert.equal(video.children[0], english);
    assert.equal(video.children[1], hindi);
    assert.equal(hindi.track.mode, "showing");
    assert.equal(english.track.mode, "disabled");
    els.subtitlesBtn.emit("click");
    assert.equal(els.menu.children[2].attrs["aria-current"], "true");
    els.menu.children[1].emit("click");
    assert.equal(english.track.mode, "showing");
    assert.equal(hindi.track.mode, "disabled");
    els.subtitlesBtn.emit("click");
    els.menu.children[0].emit("click");
    assert.equal(english.track.mode, "disabled");
    assert.equal(hindi.track.mode, "disabled");
    assert.deepEqual(messages.filter(message => message === "feedless:playback-error"), []);
});

test("media loading failures and invalid tracks are handled without exceptions", async () => {
    const failed = mountPage(null, { fetchError: true });
    await flush();
    assert.deepEqual(failed.messages, ["feedless:playback-error"]);
    const invalid = mountPage({});
    await flush();
    assert.deepEqual(invalid.messages, ["feedless:playback-error"]);
    const filtered = mountPage(baseMedia({
        qualities: [{ label: "720p", source: "video" }],
        audioTracks: [
            { label: "Bad", source: "../evil" },
            { label: "Good", source: "audio" }
        ],
        subtitles: [
            { label: "Bad", srclang: "en", source: "subtitle0?url=evil" },
            { label: "", srclang: "en", source: "subtitle1" }
        ]
    }));
    await flush();
    assert.equal(filtered.audio.src, "audio");
    assert.equal(filtered.els.audioBtn.hidden, true);
    assert.equal(filtered.els.subtitlesBtn.hidden, true);
    assert.equal(filtered.video.children.length, 0);
});
