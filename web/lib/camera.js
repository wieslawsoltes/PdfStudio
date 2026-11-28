import { makeCanvas, canvasBlob } from './images.js';
const cancelled = () => new DOMException('Camera operation cancelled.', 'AbortError');
const stopTracks = (stream) => stream?.getTracks().forEach((track) => track.stop());

/** A generation token prevents a late permission response from reopening capture. */
export class Camera {
  constructor(onFrame, onStatus) {
    this.onFrame = onFrame;
    this.onStatus = onStatus;
    this.stream = null;
    this.frameTimer = 0;
    this.facing = 'environment';
    this.processing = false;
    this.video = null;
    this.epoch = 0;
  }
  async start() {
    this.stop();
    const epoch = this.epoch;
    let stream, video;
    if (!navigator.mediaDevices?.getUserMedia)
      throw new Error(
        'Live camera capture is unavailable. Use Import to choose a photo or the camera option in your phone’s file picker.',
      );
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        video: {
          facingMode: { ideal: this.facing },
          width: { ideal: 2560 },
          height: { ideal: 1920 },
        },
        audio: false,
      });
      if (epoch !== this.epoch) throw cancelled();
      this.stream = stream;
      video = document.createElement('video');
      this.video = video;
      Object.assign(video, { muted: true, autoplay: true, playsInline: true, srcObject: stream });
      video.setAttribute('playsinline', '');
      video.style.cssText = 'position:fixed;left:-10000px;width:1px;height:1px;';
      document.body.append(video);
      await video.play();
      if (epoch !== this.epoch) throw cancelled();
      this.onStatus?.('Position the entire page in view. Hold still for a sharp capture.');
      await this.frame();
      if (epoch !== this.epoch) throw cancelled();
      this.frameTimer = setInterval(
        () =>
          void this.frame().catch((error) => {
            if (epoch === this.epoch) {
              this.onStatus?.(`Camera preview stopped: ${error.message}`);
              this.stop();
            }
          }),
        180,
      );
    } catch (error) {
      if (epoch === this.epoch) this.stop();
      else {
        stopTracks(stream);
        video?.pause();
        if (video) video.srcObject = null;
        video?.remove();
      }
      throw error;
    }
  }
  async frame() {
    if (this.processing || !this.stream || !this.video?.videoWidth || !this.video.videoHeight)
      return;
    const epoch = this.epoch,
      video = this.video;
    this.processing = true;
    let canvas;
    try {
      const scale = Math.min(1, 960 / video.videoWidth);
      canvas = makeCanvas(
        Math.max(1, Math.floor(video.videoWidth * scale)),
        Math.max(1, Math.floor(video.videoHeight * scale)),
      );
      const ctx = canvas.getContext('2d');
      ctx.drawImage(video, 0, 0, canvas.width, canvas.height);
      const pixels = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
      if (epoch === this.epoch)
        await this.onFrame?.({ width: canvas.width, height: canvas.height, pixels });
    } finally {
      if (canvas) canvas.width = canvas.height = 1;
      if (epoch === this.epoch) this.processing = false;
    }
  }
  async capture() {
    if (!this.stream || !this.video?.videoWidth) throw new Error('The camera is not ready.');
    const epoch = this.epoch,
      video = this.video,
      track = this.stream.getVideoTracks()[0];
    if (typeof ImageCapture !== 'undefined' && track) {
      try {
        const blob = await new ImageCapture(track).takePhoto();
        if (epoch !== this.epoch) throw cancelled();
        return blob;
      } catch (error) {
        if (epoch !== this.epoch || error.name === 'AbortError') throw cancelled();
      }
    }
    const canvas = makeCanvas(video.videoWidth, video.videoHeight);
    try {
      canvas.getContext('2d').drawImage(video, 0, 0);
      const blob = await canvasBlob(canvas, 'image/jpeg', 0.97);
      if (epoch !== this.epoch) throw cancelled();
      return blob;
    } finally {
      canvas.width = canvas.height = 1;
    }
  }
  async switch() {
    this.facing = this.facing === 'environment' ? 'user' : 'environment';
    await this.start();
  }
  stop() {
    this.epoch++;
    clearInterval(this.frameTimer);
    this.frameTimer = 0;
    stopTracks(this.stream);
    this.stream = null;
    this.video?.pause();
    if (this.video) this.video.srcObject = null;
    this.video?.remove();
    this.video = null;
    this.processing = false;
  }
}
