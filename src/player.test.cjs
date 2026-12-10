"use strict";
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const html = fs.readFileSync(`${__dirname}/player.html`, "utf8");
const sandbox = { module: { exports: {} } };
vm.runInNewContext(html.match(/<script>([\s\S]*?)<\/script>/)[1], sandbox);
const { pairedTransport } = sandbox.module.exports;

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

test("page forwards fullscreen and F5 to the parent without reloading", async () => {
    const video = new Media();
    const audio = new Media();
    const events = new Map();
    const button = {
        addEventListener(name, handler) { events.set(`button:${name}`, handler); },
        setAttribute() {}
    };
    const messages = [];
    const page = {
        document: { getElementById: id => ({ video, audio, fullscreen: button })[id] },
        window: {
            ipc: { postMessage: message => messages.push(message) },
            addEventListener: (name, handler) => events.set(name, handler)
        },
        fetch: async () => ({ ok: true, json: async () => ({ audio: true, startSeconds: 42 }) }),
        AbortSignal,
        setInterval: () => 1,
        clearInterval() {}
    };
    vm.runInNewContext(html.match(/<script>([\s\S]*?)<\/script>/)[1], page);
    await flush();
    assert.equal(video.src, "video");
    assert.equal(audio.src, "audio");
    for (const item of [video, audio]) {
        item.readyState = 1;
        item.emit("loadedmetadata");
        assert.equal(item.currentTime, 42);
    }
    video.currentTime = 47;
    video.duration = 100;
    video.emit("timeupdate");
    video.currentTime = 48;
    video.emit("timeupdate");
    assert.deepEqual(messages, ["feedless:progress:47:100"]);
    video.emit("pause");
    assert.equal(messages.at(-1), "feedless:progress:48:100");
    events.get("button:click")();
    let prevented = 0;
    let stopped = 0;
    const key = (value, repeat = false) => events.get("keydown")({
        key: value, repeat,
        preventDefault() { prevented++; },
        stopImmediatePropagation() { stopped++; }
    });
    key("Escape");
    key("F5");
    key("F5", true);
    assert.deepEqual(messages.slice(-3), [
        "feedless:fullscreen:true", "feedless:fullscreen:false", "feedless:refresh-feed"
    ]);
    assert.equal(prevented, 3);
    assert.equal(stopped, 2);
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
