import {createWorker} from 'tesseract.js';
import {imageDataCanvas} from './images.js';
/** Tesseract stays in its own worker; one language worker is reused per session. */
export class OcrEngine {
  constructor(onProgress){this.worker=null;this.language=null;this.onProgress=onProgress;}
  async recognize(image,language='eng'){
    if(!/^(eng|pol|deu|fra|spa|ita|por|nld)(\+(eng|pol|deu|fra|spa|ita|por|nld))*$/.test(language))throw new Error('Unsupported OCR language.');
    if(!this.worker||this.language!==language){await this.worker?.terminate();this.worker=await createWorker(language,1,{workerPath:new URL('vendor/tesseract-worker.min.js',document.baseURI).href,corePath:new URL('vendor/tesseract-core/',document.baseURI).href,logger:status=>this.onProgress(status.status,status.progress||0)});this.language=language;}
    const canvas=imageDataCanvas(image);
    try{
      const result=await this.worker.recognize(canvas,{}, {text:true,blocks:true});
      const words=(result.data.blocks||[]).flatMap(block=>(block.paragraphs||[]).flatMap(paragraph=>(paragraph.lines||[]).flatMap(line=>line.words||[])));
      return {text:result.data.text,words:words.map(word=>({text:word.text,confidence:word.confidence,x:word.bbox.x0/image.width,y:word.bbox.y0/image.height,width:(word.bbox.x1-word.bbox.x0)/image.width,height:(word.bbox.y1-word.bbox.y0)/image.height}))};
    }finally{canvas.width=canvas.height=1;}
  }
  async close(){await this.worker?.terminate();this.worker=null;}
}
