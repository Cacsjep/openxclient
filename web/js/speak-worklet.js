// The microphone's samples for speak.js, block by block. It runs on the sound card's thread, so all the
// work is left to the page.
registerProcessor('speak', class extends AudioWorkletProcessor {
  process(inputs) {
    const channel = inputs[0]?.[0];
    // A copy: the browser uses the block again.
    if (channel) this.port.postMessage(channel.slice());
    return true;
  }
});
