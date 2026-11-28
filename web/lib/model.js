/** Persistent, image-free document model. Original blobs live in AssetStore. */
export const PROJECT_VERSION = 1;
export const MAX_PAGES = 500;
export const DEFAULT_ADJUSTMENTS = Object.freeze({preset:'original',brightness:0,contrast:0,saturation:0,sharpen:0,denoise:0,shadow:0,deskew:0});
export const DEFAULT_EXPORT = Object.freeze({paper:'A4',quality:90,dpi:200,margins:10,orientation:'auto',pageNumbers:false,author:'',subject:'',watermark:'',format:'jpeg'});
export function newDocument() {return {version:PROJECT_VERSION,id:crypto.randomUUID(),title:'Untitled document',pages:[],export:{...DEFAULT_EXPORT},modified:Date.now()};}
export function newPage(sourceId,name,width,height,extra={}) {
  if (!Number.isInteger(width)||!Number.isInteger(height)||width<1||height<1) throw new Error('Image dimensions must be positive integers.');
  return {id:crypto.randomUUID(),sourceId,name,width,height,rotation:0,crop:null,adjustments:{...DEFAULT_ADJUSTMENTS},annotations:[],ocr:[],...extra};
}
export function isEdited(page) {return !!page.crop || Object.entries(DEFAULT_ADJUSTMENTS).some(([key,value])=>page.adjustments[key]!==value);}
export function clone(value) {return structuredClone(value);}
export function clamp(value,min,max) {return Math.min(max,Math.max(min,Number(value)||0));}
export function validQuad(points) {
  if (!Array.isArray(points)||points.length!==4||points.some(p=>!Array.isArray(p)||p.length!==2||p.some(v=>!Number.isFinite(v)||v<0||v>1))) return false;
  let sign=0,area=0;
  for(let i=0;i<4;i++) {const a=points[i],b=points[(i+1)%4],c=points[(i+2)%4]; const z=(b[0]-a[0])*(c[1]-b[1])-(b[1]-a[1])*(c[0]-b[0]); if(Math.abs(z)<1e-5) return false; if(sign && Math.sign(z)!==sign) return false;sign=Math.sign(z);area+=a[0]*b[1]-a[1]*b[0];}
  return sign>0 && area>0.002;
}
export function pipelineFor(page,width,height) {
  const a=page.adjustments;
  return {
    quad:page.crop?{points:page.crop.map(([x,y])=>({x:x*(width-1),y:y*(height-1)}))}:null,
    rotation_quarters:((page.rotation/90)%4+4)%4,rotation_degrees:a.deskew||0,
    adjustments:{brightness:(a.brightness||0)/100,contrast:1+(a.contrast||0)/100,saturation:1+(a.saturation||0)/100,sharpness:(a.sharpen||0)/40,denoise:Math.round((a.denoise||0)/50),illumination:(a.shadow||0)/100,auto_levels:a.preset==='auto'},
    filter:a.preset==='bw'?'black_white':a.preset==='grayscale'?'grayscale':a.preset==='color'||a.preset==='auto'?'color':'original'
  };
}
export function rotatePoint([x,y],quarterTurns) {for(let i=0;i<((quarterTurns%4)+4)%4;i++) [x,y]=[1-y,x];return [x,y];}
export function rotatePage(page,degrees) {
  const turns=Math.round(degrees/90);page.rotation=((page.rotation+turns*90)%360+360)%360;
  for(const a of page.annotations){if(a.points)a.points=a.points.map(p=>rotatePoint(p,turns));if(a.point)a.point=rotatePoint(a.point,turns);}
  page.ocr=[];
}
export function validateDocument(value) {
  if(!value || value.version!==PROJECT_VERSION || !Array.isArray(value.pages) || value.pages.length>MAX_PAGES) throw new Error('Unsupported or invalid Pdf Studio project.');
  const ids=new Set();
  for(const p of value.pages){
    if(typeof p.id!=='string'||!p.id||ids.has(p.id)||typeof p.sourceId!=='string'||!p.sourceId)throw new Error('Invalid page identity.');ids.add(p.id);
    if(!Number.isInteger(p.width)||!Number.isInteger(p.height)||p.width<1||p.height<1||p.width>20000||p.height>20000)throw new Error('Invalid page dimensions.');
    if(p.crop&&!validQuad(p.crop))throw new Error('Invalid page crop.');
    if(![0,90,180,270].includes(p.rotation))throw new Error('Invalid page rotation.');
    p.adjustments={...DEFAULT_ADJUSTMENTS,...p.adjustments};
    for(const key of ['brightness','contrast','saturation','sharpen','denoise','shadow','deskew']) if(!Number.isFinite(p.adjustments[key]))throw new Error('Invalid adjustment.');
    if(!Array.isArray(p.annotations)||p.annotations.length>10000||!Array.isArray(p.ocr))throw new Error('Invalid annotations.');
  }
  value.title=String(value.title||'Untitled document').slice(0,250);value.export={...DEFAULT_EXPORT,...value.export};return value;
}
export class History {
  constructor(document,limit=80){this.document=clone(document);this.undoStack=[];this.redoStack=[];this.limit=limit;}
  change(label,mutator){const next=clone(this.document);mutator(next);if(JSON.stringify(next)===JSON.stringify(this.document))return false;next.modified=Date.now();this.undoStack.push({label,document:this.document});if(this.undoStack.length>this.limit)this.undoStack.shift();this.document=next;this.redoStack=[];return true;}
  undo(){const previous=this.undoStack.pop();if(!previous)return false;this.redoStack.push({label:previous.label,document:this.document});this.document=previous.document;return true;}
  redo(){const next=this.redoStack.pop();if(!next)return false;this.undoStack.push({label:next.label,document:this.document});this.document=next.document;return true;}
  replace(document){this.document=clone(validateDocument(document));this.undoStack=[];this.redoStack=[];}
}
