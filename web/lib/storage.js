import { zip, unzip, strToU8, strFromU8 } from 'fflate';
import { validateDocument } from './model.js';

const DB_NAME='pdf-studio-v1';
const MAX_ARCHIVE_BYTES=512*1024*1024;
function requestResult(request){return new Promise((resolve,reject)=>{request.onsuccess=()=>resolve(request.result);request.onerror=()=>reject(request.error);});}
/** Originals are immutable blobs; history stores references instead of image copies. */
export class AssetStore {
  constructor(){this.memory=new Map();this.db=null;this.error=null;}
  async open(){
    try {
      const request=indexedDB.open(DB_NAME,1);
      request.onupgradeneeded=()=>{request.result.createObjectStore('assets');request.result.createObjectStore('documents');};
      this.db=await requestResult(request);
    }catch(error){this.error=error;}
    return this;
  }
  async transaction(store,mode,operation){
    if(!this.db)throw this.error||new Error('Local browser storage is unavailable.');
    return new Promise((resolve,reject)=>{const tx=this.db.transaction(store,mode);let value;const request=operation(tx.objectStore(store));request.onsuccess=()=>{value=request.result;};tx.oncomplete=()=>resolve(value);tx.onerror=()=>reject(tx.error||request.error);tx.onabort=()=>reject(tx.error||new Error('Storage transaction aborted.'));});
  }
  async put(blob,id=crypto.randomUUID()){
    if(!(blob instanceof Blob))throw new Error('An image source must be a file or blob.');
    this.memory.set(id,blob);
    if(this.db){try{await this.transaction('assets','readwrite',store=>store.put(blob,id));}catch(error){this.error=error;}}
    return id;
  }
  async get(id){
    if(this.memory.has(id))return this.memory.get(id);
    const blob=await this.transaction('assets','readonly',store=>store.get(id));
    if(!blob)throw new Error('An original image is missing. Open the saved project again.');
    this.memory.set(id,blob);return blob;
  }
  async save(document){await this.transaction('documents','readwrite',store=>store.put(document,'current'));}
  async restore(){if(!this.db)return null;const value=await this.transaction('documents','readonly',store=>store.get('current'));return value?validateDocument(value):null;}
  async pack(document){
    const files={'document.json':strToU8(JSON.stringify(document))};
    for(const id of new Set(document.pages.flatMap(page=>[page.sourceId,page.pdfSourceId].filter(Boolean))))files[`assets/${id}`]=new Uint8Array(await (await this.get(id)).arrayBuffer());
    return new Promise((resolve,reject)=>zip(files,{level:1},(error,data)=>error?reject(error):resolve(new Blob([data],{type:'application/zip'}))));
  }
  async unpack(file){
    if(file.size>MAX_ARCHIVE_BYTES)throw new Error('Project exceeds the 512 MB import limit.');
    const bytes=new Uint8Array(await file.arrayBuffer());let total=0;
    const files=await new Promise((resolve,reject)=>unzip(bytes,{filter:entry=>{
      total+=entry.originalSize;
      if(total>MAX_ARCHIVE_BYTES||entry.originalSize>MAX_ARCHIVE_BYTES)throw new Error('Project expands beyond the 512 MB import limit.');
      return entry.name==='document.json'||/^assets\/[a-zA-Z0-9-]{1,80}$/.test(entry.name);
    }},(error,data)=>error?reject(error):resolve(data)));
    if(!files['document.json'])throw new Error('This file is not a Pdf Studio project.');
    const document=validateDocument(JSON.parse(strFromU8(files['document.json'])));
    const ids=new Set(document.pages.flatMap(page=>[page.sourceId,page.pdfSourceId].filter(Boolean)));
    for(const id of ids){const data=files[`assets/${id}`];if(!data)throw new Error('The project is missing an original image.');}
    // Give imported sources fresh identities, so opening a project cannot replace
    // another document's immutable originals, including those in undo history.
    const remap=new Map();
    for(const id of ids)remap.set(id,await this.put(new Blob([files[`assets/${id}`]])));
    for(const page of document.pages){page.sourceId=remap.get(page.sourceId);if(page.pdfSourceId)page.pdfSourceId=remap.get(page.pdfSourceId);}
    document.id=crypto.randomUUID();return document;
  }
}
export function download(blob,name){const url=URL.createObjectURL(blob);const anchor=document.createElement('a');anchor.href=url;anchor.download=name;anchor.hidden=true;document.body.append(anchor);anchor.click();anchor.remove();setTimeout(()=>URL.revokeObjectURL(url),60000);}
export function safeFilename(title){return String(title||'document').replace(/[<>:"/\\|?*\u0000-\u001F]/g,'-').replace(/[. ]+$/,'').slice(0,160)||'document';}
