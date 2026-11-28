/** Serial worker queue bounds peak memory while keeping the FerroUI thread responsive. */
export class Processor {
  constructor(){this.serial=Promise.resolve();this.sequence=0;this.pending=new Map();this.worker=new Worker(new URL('processing-worker.js',document.baseURI),{type:'module'});
    this.worker.onmessage=({data})=>{const item=this.pending.get(data.id);if(!item)return;this.pending.delete(data.id);data.error?item.reject(new Error(data.error)):item.resolve(data.result);};
    this.worker.onerror=event=>{for(const item of this.pending.values())item.reject(new Error(event.message||'The image engine could not load. Reload Pdf Studio.'));this.pending.clear();};
  }
  call(operation,image={},settings={}){
    const run=()=>new Promise((resolve,reject)=>{const id=++this.sequence;this.pending.set(id,{resolve,reject});const pixels=image.pixels?.slice().buffer;this.worker.postMessage({id,operation,pixels,width:image.width,height:image.height,settings},pixels?[pixels]:[]);});
    const task=this.serial.then(run,run);this.serial=task.catch(()=>{});return task;
  }
  ready(){return this.call('ready');}
  close(){this.worker.terminate();for(const item of this.pending.values())item.reject(new Error('Processing cancelled.'));this.pending.clear();}
}
