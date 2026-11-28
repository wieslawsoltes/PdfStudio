import {makeCanvas,canvasBlob,decodeImage} from './images.js';

/** Camera adapter prefers full-resolution still capture, with a video fallback. */
export class Camera {
  constructor(onFrame,onStatus){this.onFrame=onFrame;this.onStatus=onStatus;this.stream=null;this.frameTimer=0;this.facing='environment';this.processing=false;this.video=null;}
  async start(){
    this.stop();
    if(!navigator.mediaDevices?.getUserMedia)throw new Error('Live camera capture is unavailable. Use Import to choose a photo or the camera option in your phone’s file picker.');
    this.stream=await navigator.mediaDevices.getUserMedia({video:{facingMode:{ideal:this.facing},width:{ideal:2560},height:{ideal:1920}},audio:false});
    this.video=document.createElement('video');Object.assign(this.video,{muted:true,autoplay:true,playsInline:true,srcObject:this.stream});this.video.setAttribute('playsinline','');this.video.style.cssText='position:fixed;left:-10000px;width:1px;height:1px;';document.body.append(this.video);await this.video.play();
    this.onStatus('Position the entire page in view. Hold still for a sharp capture.');
    this.frameTimer=setInterval(()=>this.frame(),180);
    await this.frame();
  }
  async frame(){
    if(this.processing||!this.stream||!this.video?.videoWidth)return;
    this.processing=true;
    try{const scale=Math.min(1,960/this.video.videoWidth);const canvas=makeCanvas(Math.round(this.video.videoWidth*scale),Math.round(this.video.videoHeight*scale));const ctx=canvas.getContext('2d');ctx.drawImage(this.video,0,0,canvas.width,canvas.height);const pixels=ctx.getImageData(0,0,canvas.width,canvas.height).data;await this.onFrame({width:canvas.width,height:canvas.height,pixels});canvas.width=canvas.height=1;}finally{this.processing=false;}
  }
  async capture(){
    if(!this.stream||!this.video?.videoWidth)throw new Error('The camera is not ready.');
    const track=this.stream.getVideoTracks()[0];
    if(typeof ImageCapture!=='undefined'){try{return await new ImageCapture(track).takePhoto();}catch{/* Safari and some drivers expose video capture only. */}}
    const canvas=makeCanvas(this.video.videoWidth,this.video.videoHeight);canvas.getContext('2d').drawImage(this.video,0,0);const blob=await canvasBlob(canvas,'image/jpeg',.97);canvas.width=canvas.height=1;return blob;
  }
  async switch(){this.facing=this.facing==='environment'?'user':'environment';await this.start();}
  stop(){clearInterval(this.frameTimer);this.stream?.getTracks().forEach(track=>track.stop());this.stream=null;this.video?.remove();this.video=null;}
}
