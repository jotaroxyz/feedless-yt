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

// queued media events and deferred play promises reproduce native transport races.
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
    // a late native completion must not restart either stream.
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
    // a play attempt completing under the popup must not restart either stream.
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
    // a user pause is not undone by the popup clearing.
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
    for (const id of ["stage", "controls", "toggle", "seek", "time", "quality", "menu", "fullscreenBtn", "volume", "volumeBtn", "popupDim"]) {
        els[id] = new El();
    }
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
    // the server-selected default track (native-resolution match) plays first.
    assert.equal(video.src, "video1");
    assert.equal(audio.src, "audio");
    assert.equal(els.stage.style.background, "#112233");
    // saved volume is applied to both elements before playback.
    assert.equal(video.volume, 0.4);
    assert.equal(audio.volume, 0.4);
    assert.equal(els.volume.value, "40");
    // the menu lists every offered track.
    assert.equal(els.quality.textContent, "720p");
    assert.equal(els.quality.hidden, false);
    // nothing has buffered yet, so the toggle is a disabled spinner.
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
    // scrubbing previews the target time before committing the seek.
    els.seek.value = "30";
    els.seek.emit("input");
    assert.equal(els.time.textContent, "0:30 / 1:40");
    els.seek.emit("change");
    assert.equal(video.currentTime, 30);
    // volume slider applies live and only reports on commit.
    els.volume.value = "70";
    els.volume.emit("input");
    assert.equal(video.volume, 0.7);
    assert.equal(audio.volume, 0.7);
    assert.equal(messages.includes("feedless:volume:70"), false);
    els.volume.emit("change");
    assert.equal(messages.at(-1), "feedless:volume:70");
    // mute zeroes the volume; unmuting restores the last level.
    els.volumeBtn.emit("click");
    assert.equal(video.volume, 0);
    assert.equal(els.volume.value, "0");
    assert.equal(messages.at(-1), "feedless:volume:0");
    els.volumeBtn.emit("click");
    assert.equal(video.volume, 0.7);
    assert.equal(messages.at(-1), "feedless:volume:70");
    // a pointer-driven change releases focus on commit so auto-hide can
    // re-arm; a keyboard change (no pointerdown) keeps it.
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
    // switching quality swaps the source but keeps position and playback.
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
    // a track that fails to load rolls back to the previous one.
    els.menu.children[1].emit("click");
    assert.equal(video.src, "video1");
    video.emit("error");
    assert.equal(video.src, "video");
    assert.equal(els.quality.textContent, "1080p");
    video.currentTime = 0;
    video.emit("loadedmetadata");
    assert.equal(video.currentTime, 33);
    assert.equal(messages.includes("feedless:playback-error"), false);
    // buffering swaps the toggle for an unclickable spinner until canplay.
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
    // the toggle button pauses both streams through the transport.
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
    // arrow keys on the volume slider adjust volume, not the position.
    key("ArrowRight", { target: els.volume });
    assert.equal(video.currentTime, 38);
    key(" ", { target: { tagName: "BUTTON" } });
    assert.equal(video.paused, true);
    key(" ");
    await flush();
    assert.equal(video.paused, false);
    key("ArrowLeft");
    assert.equal(video.currentTime, 33);
    // audio-only buffering also spins, and `ended` never leaves it stuck.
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
    // the parent can sync page state for shortcuts it handled itself.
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
    // a modal popup dims the video in-page and inertizes the stage.
    page.window.feedlessSetPopupPaused(true);
    await flush();
    assert.equal(video.paused, true);
    assert.equal(audio.paused, true);
    assert.equal(els.popupDim.style.opacity, "1");
    assert.equal(els.stage.style.pointerEvents, "none");
    page.window.feedlessSetPopupPaused(false);
    assert.equal(els.popupDim.style.opacity, "0");
    assert.equal(els.stage.style.pointerEvents, "");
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
