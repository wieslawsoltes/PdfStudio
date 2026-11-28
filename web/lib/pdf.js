import {PDFDocument,rgb,degrees,PDFName,PDFString,setTextRenderingMode,TextRenderingMode} from 'pdf-lib';
import fontkit from '@pdf-lib/fontkit';
import {newPage,isEdited,clamp} from './model.js';
import {makeCanvas,canvasBlob,imageDataCanvas} from './images.js';
import {paintAnnotations,hasRedactions} from './annotations.js';

let rendererPromise;
export async function pdfRenderer(){
  if(!rendererPromise)rendererPromise=import(new URL('vendor/pdf.mjs',document.baseURI).href).then(pdfjs=>{pdfjs.GlobalWorkerOptions.workerSrc=new URL('vendor/pdf.worker.mjs',document.baseURI).href;return pdfjs;});
  return rendererPromise;
}
export async function importPdf(file,assets,onProgress,remaining=500){
  const pdfjs=await pdfRenderer();
  const task=pdfjs.getDocument({data:new Uint8Array(await file.arrayBuffer()),isEvalSupported:false,cMapUrl:new URL('vendor/cmaps/',document.baseURI).href,cMapPacked:true,standardFontDataUrl:new URL('vendor/standard_fonts/',document.baseURI).href,wasmUrl:new URL('vendor/pdfjs-wasm/',document.baseURI).href});
  const pdf=await task.promise;const pages=[];
  try{
    if(pdf.numPages>remaining)throw new Error(`This PDF contains ${pdf.numPages} pages. A project supports up to 500 pages.`);
    const pdfSourceId=await assets.put(file);
    for(let index=0;index<pdf.numPages;index++){
      onProgress(`Importing ${file.name}: page ${index+1} of ${pdf.numPages}`,index/pdf.numPages);
      const source=await pdf.getPage(index+1);const natural=source.getViewport({scale:1});
      const scale=Math.min(200/72,Math.sqrt(16_000_000/(natural.width*natural.height)));
      const viewport=source.getViewport({scale});const canvas=makeCanvas(Math.ceil(viewport.width),Math.ceil(viewport.height));
      await source.render({canvasContext:canvas.getContext('2d'),canvas,viewport,background:'#fff'}).promise;
      const blob=await canvasBlob(canvas);const sourceId=await assets.put(blob);
      pages.push(newPage(sourceId,`${file.name.replace(/\.pdf$/i,'')} · ${index+1}`,canvas.width,canvas.height,{pdfSourceId,pdfPage:index,pdfWidth:natural.width,pdfHeight:natural.height,pdfRotation:source.rotate}));
      source.cleanup();canvas.width=canvas.height=1;
    }
    return pages;
  }finally{await pdf.destroy();}
}
const PAPER={A3:[297,420],A4:[210,297],A5:[148,210],Letter:[215.9,279.4],Legal:[215.9,355.6]};
const mm=value=>value*72/25.4;
export function pageGeometry(width,height,options){
  let size=PAPER[options.paper];let pageWidth,pageHeight;
  if(!size){pageWidth=width*72/clamp(options.dpi,72,600);pageHeight=height*72/clamp(options.dpi,72,600);}else{[pageWidth,pageHeight]=size.map(mm);}
  const landscape=options.orientation==='landscape'||(options.orientation==='auto'&&width>height);
  if(size&&landscape)[pageWidth,pageHeight]=[pageHeight,pageWidth];
  const margin=Math.min(mm(clamp(options.margins,0,80)),(Math.min(pageWidth,pageHeight)-1)/2);
  const scale=Math.min((pageWidth-2*margin)/width,(pageHeight-2*margin)/height);
  const imageWidth=width*scale,imageHeight=height*scale;
  return {pageWidth,pageHeight,left:(pageWidth-imageWidth)/2,bottom:(pageHeight-imageHeight)/2,width:imageWidth,height:imageHeight};
}
function color(hex){const match=/^#([0-9a-f]{6})$/i.exec(hex||'');const value=parseInt(match?.[1]||'1a1a1a',16);return rgb((value>>16)/255,((value>>8)&255)/255,(value&255)/255);}
function position(g,p){return {x:g.left+p[0]*g.width,y:g.bottom+(1-p[1])*g.height};}
function drawAnnotations(page,annotations,g,font){
  for(const a of annotations){
    const c=color(a.color);const points=a.points||[];
    if(a.kind==='text'){const p=position(g,a.point||[.1,.1]);const size=(a.size||.03)*g.width;page.drawText(a.text||'',{...p,y:p.y-size,font,size,color:c,lineHeight:size*1.2});}
    else if(['highlight','rectangle','redact'].includes(a.kind)&&points.length>=2){
      const start=position(g,points[0]),end=position(g,points.at(-1));const options={x:Math.min(start.x,end.x),y:Math.min(start.y,end.y),width:Math.abs(start.x-end.x),height:Math.abs(start.y-end.y)};
      if(a.kind==='highlight')page.drawRectangle({...options,color:rgb(1,.83,.23),opacity:.32});
      else if(a.kind==='redact')page.drawRectangle({...options,color:rgb(0,0,0)});
      else page.drawRectangle({...options,borderColor:c,borderWidth:(a.width||.003)*g.width});
    }else for(let i=1;i<points.length;i++)page.drawLine({start:position(g,points[i-1]),end:position(g,points[i]),color:c,thickness:(a.width||.003)*g.width});
  }
}
/** Preserve PDF vector content; edited/redacted pages use freshly processed pixels. */
export async function assemblePdf(document,assets,renderPage,onProgress=()=>{}){
  if(!document.pages.length)throw new Error('Add at least one page before exporting.');
  const pdf=await PDFDocument.create();pdf.registerFontkit(fontkit);
  pdf.setTitle(document.title);pdf.setAuthor(document.export.author||'');pdf.setSubject(document.export.subject||'');pdf.setCreator('Pdf Studio');pdf.setProducer('Pdf Studio / PDF-lib');pdf.setLanguage('en');
  const options=document.export;
  const fontBytes=new Uint8Array(await (await fetch(new URL('vendor/DejaVuSans.ttf',globalThis.document.baseURI))).arrayBuffer());
  const font=await pdf.embedFont(fontBytes,{subset:true});const originalPdfs=new Map();
  for(let index=0;index<document.pages.length;index++){
    const source=document.pages[index];onProgress(`Exporting page ${index+1} of ${document.pages.length}`,index/document.pages.length);
    const odd=(source.rotation/90)%2===1;let width=odd?source.height:source.width,height=odd?source.width:source.height;
    const vector=source.pdfSourceId&&!isEdited(source)&&!hasRedactions(source);
    let prepared;
    if(!vector){prepared=await renderPage(source);width=prepared.width;height=prepared.height;}
    const g=pageGeometry(width,height,options);const page=pdf.addPage([g.pageWidth,g.pageHeight]);
    page.drawRectangle({x:0,y:0,width:g.pageWidth,height:g.pageHeight,color:rgb(1,1,1)});
    if(vector){
      if(!originalPdfs.has(source.pdfSourceId))originalPdfs.set(source.pdfSourceId,await PDFDocument.load(await (await assets.get(source.pdfSourceId)).arrayBuffer()));
      const original=originalPdfs.get(source.pdfSourceId);const embedded=await pdf.embedPage(original.getPage(source.pdfPage));
      const rotation=((source.pdfRotation||0)+source.rotation)%360;
      const rawWidth=rotation%180?g.height:g.width,rawHeight=rotation%180?g.width:g.height;
      const x=g.left+(rotation===180||rotation===270?g.width:0),y=g.bottom+(rotation===90||rotation===180?g.height:0);
      page.drawPage(embedded,{x,y,width:rawWidth,height:rawHeight,rotate:degrees(-rotation)});
    }else{
      // A redaction is burned into a new image; neither the original page stream
      // nor the original OCR layer is copied into the resulting PDF.
      const raster=hasRedactions(source)?paintAnnotations(prepared,source.annotations.filter(a=>a.kind==='redact')):prepared;
      const canvas=imageDataCanvas(raster);const lossless=options.format==='png'||source.adjustments.preset==='bw';
      const imageBytes=await (await canvasBlob(canvas,lossless?'image/png':'image/jpeg',clamp(options.quality,25,100)/100)).arrayBuffer();canvas.width=canvas.height=1;
      const image=lossless?await pdf.embedPng(imageBytes):await pdf.embedJpg(imageBytes);
      page.drawImage(image,{x:g.left,y:g.bottom,width:g.width,height:g.height});
    }
    drawAnnotations(page,source.annotations.filter(a=>a.kind!=='redact'),g,font);
    if(!hasRedactions(source)&&source.ocr?.length){
      page.pushOperators(setTextRenderingMode(TextRenderingMode.Invisible));
      for(const word of source.ocr){
        if(!word.text?.trim())continue;const p=position(g,[word.x,word.y+word.height]);const size=Math.max(1,word.height*g.height*.85);
        page.drawText(word.text,{...p,font,size,maxWidth:word.width*g.width});
      }
      page.pushOperators(setTextRenderingMode(TextRenderingMode.Fill));
    }
    if(options.watermark)page.drawText(options.watermark,{x:g.pageWidth*.15,y:g.pageHeight*.5,font,size:Math.min(42,g.pageWidth/12),color:rgb(.35,.35,.35),opacity:.18,rotate:degrees(30)});
    if(options.pageNumbers){const label=`${index+1} / ${document.pages.length}`;page.drawText(label,{x:(g.pageWidth-font.widthOfTextAtSize(label,9))/2,y:10,font,size:9,color:rgb(.4,.4,.4)});}
    page.node.set(PDFName.of('PdfStudioLabel'),PDFString.of(source.name));
  }
  return new Blob([await pdf.save({useObjectStreams:true,addDefaultPage:false})],{type:'application/pdf'});
}
