import {DEFAULT_ADJUSTMENTS,clone,clamp,validQuad,rotatePage,MAX_PAGES,newDocument} from './model.js';
import {decodeImage} from './images.js';

/** UI commands, keyboard shortcuts, and integrations share the same dispatcher. */
export function installCommands(studio,pickers){
  const selectedIds=()=>studio.selection.size?studio.selection:new Set(studio.selectedId?[studio.selectedId]:[]);
  const edit=(label,fn,options)=>{const ids=selectedIds();studio.change(label,doc=>{for(const page of doc.pages)if(ids.has(page.id))fn(page);},options);};
  return function dispatch(command){
    if(typeof command==='string')command=JSON.parse(command);
    const {type,value,key}=command;
    if(studio.busy&&!['camera-close','crop-cancel','cancel'].includes(type))return;
    try{
      switch(type){
        case 'new-document':studio.camera.stop();studio.cameraOpen=false;studio.change('New document',doc=>Object.assign(doc,newDocument()));studio.selectedId=null;studio.selection.clear();studio.tool='select';studio.compare=false;studio.status='New document';studio.publish();return;
        case 'import':pickers.files.click();return;
        case 'open-project':pickers.project.click();return;
        case 'save-project':return studio.run('Saving project…',()=>studio.saveProject());
        case 'export':return studio.run('Preparing PDF…',()=>studio.exportPdf());
        case 'export-selected':return studio.run('Preparing selected pages…',()=>studio.exportPdf(true));
        case 'export-image':case 'export-png':return studio.run('Preparing PNG…',()=>studio.exportImage());
        case 'sample':return studio.run('Opening sample scan…',async()=>{const response=await fetch(new URL('samples/scan-photo.png',document.baseURI));if(!response.ok)throw new Error('Sample scan could not be loaded.');await studio.importFiles([new File([await response.blob()],'Sample document scan.png',{type:'image/png'})]);});
        case 'add-blank':if(studio.document.pages.length>=MAX_PAGES)throw new Error('This document has reached the 500-page limit.');return studio.run('Adding page…',()=>studio.addBlank());
        case 'camera':return studio.run('Starting camera…',async()=>{studio.cameraOpen=true;studio.tool='select';studio.publish();try{await studio.camera.start();}catch(error){studio.cameraOpen=false;throw error;}});
        case 'camera-capture':if(studio.document.pages.length>=MAX_PAGES)throw new Error('This document has reached the 500-page limit.');return studio.run('Capturing page…',()=>studio.capture());
        case 'camera-switch':return studio.run('Switching camera…',()=>studio.camera.switch());
        case 'camera-close':studio.camera.stop();studio.cameraOpen=false;studio.status='Review your captured pages, then export a PDF';studio.publish();studio.scheduleRender();return;
        case 'undo':case 'redo':studio.history[type]();studio.ensureSelection();studio.draftCrop=null;studio.tool='select';studio.scheduleSave();studio.publish();studio.scheduleRender();void studio.refreshThumbnails();return;
        case 'select-page':studio.selectedId=command.id;studio.selection=new Set([command.id]);studio.tool='select';studio.compare=false;studio.zoom=1;studio.publish();studio.scheduleRender();return;
        case 'select-page-toggle':if(command.value)studio.selection.add(command.id);else studio.selection.delete(command.id);studio.publish();return;
        case 'select-all':studio.selection=new Set(studio.document.pages.map(p=>p.id));studio.publish();return;
        case 'move-page':{
          const ids=selectedIds(),direction=command.direction===-1?-1:1;
          studio.change('Reorder pages',doc=>{if(direction<0){for(let i=1;i<doc.pages.length;i++)if(ids.has(doc.pages[i].id)&&!ids.has(doc.pages[i-1].id))[doc.pages[i-1],doc.pages[i]]=[doc.pages[i],doc.pages[i-1]];}else{for(let i=doc.pages.length-2;i>=0;i--)if(ids.has(doc.pages[i].id)&&!ids.has(doc.pages[i+1].id))[doc.pages[i],doc.pages[i+1]]=[doc.pages[i+1],doc.pages[i]];}},{render:false});return;}
        case 'duplicate':{
          if(studio.document.pages.length+selectedIds().size>MAX_PAGES)throw new Error('Duplicating these pages would exceed the 500-page limit.');const ids=selectedIds();studio.change('Duplicate pages',doc=>{doc.pages=doc.pages.flatMap(p=>ids.has(p.id)?[p,{...clone(p),id:crypto.randomUUID(),name:`${p.name} copy`}]:[p]);},{render:false});void studio.refreshThumbnails();return;}
        case 'delete':{const ids=selectedIds();studio.change('Delete pages',doc=>{doc.pages=doc.pages.filter(p=>!ids.has(p.id));});studio.selection.clear();studio.ensureSelection();studio.publish();return;}
        case 'rotate':edit('Rotate pages',p=>rotatePage(p,Number(command.degrees)||90));return;
        case 'rename-document':studio.change('Rename document',doc=>{doc.title=String(value).slice(0,250);},{render:false,coalesce:true});return;
        case 'rename-page':if(studio.page){const id=studio.page.id;studio.change('Rename page',doc=>{doc.pages.find(p=>p.id===id).name=String(value).slice(0,250);},{render:false,coalesce:true});}return;
        case 'tool':{
          if(!studio.page)return;studio.tool=command.tool;studio.compare=false;
          if(studio.tool==='crop')studio.draftCrop=clone(studio.page.crop||[[0,0],[1,0],[1,1],[0,1]]);
          studio.publish();studio.scheduleRender();return;}
        case 'crop-change':studio.draftCrop=command.points;return;
        case 'crop-aspect':if(['auto','a4','a4-landscape','letter','letter-landscape'].includes(value))edit('Perspective aspect',p=>{p.cropAspect=value;p.ocr=[];p.ocrText='';});return;
        case 'apply-crop':{
          const points=command.points||studio.draftCrop;if(!validQuad(points))throw new Error('Crop corners must form a clockwise, convex page boundary.');if(!studio.page)return;
          const id=studio.page.id;studio.change('Perspective crop',doc=>{const p=doc.pages.find(p=>p.id===id);p.crop=clone(points);p.ocr=[];p.ocrText='';});studio.tool='select';studio.draftCrop=null;studio.status='Perspective corrected. Original image retained.';studio.publish();studio.scheduleRender();return;}
        case 'crop-cancel':studio.tool='select';studio.draftCrop=null;studio.publish();studio.scheduleRender();return;
        case 'auto-crop':return studio.run('Detecting document boundaries…',()=>studio.findEdges());
        case 'auto-enhance':edit('Auto clean',p=>{p.adjustments={...DEFAULT_ADJUSTMENTS,preset:'auto',shadow:50,sharpen:15};p.ocr=[];p.ocrText='';});return;
        case 'auto-deskew':return studio.run('Measuring text alignment…',async()=>{if(!studio.page)return;const p=studio.page;const image=await studio.processed({...p,adjustments:{...p.adjustments,deskew:0}},1400);const result=await studio.processor.call('skew',image);edit('Align text',page=>{page.adjustments.deskew=result.degrees;page.ocr=[];page.ocrText='';});studio.status=`Text alignment corrected by ${result.degrees.toFixed(2)}°`;});
        case 'preset':if(!['original','auto','color','grayscale','bw'].includes(value))return;edit('Change scan filter',p=>{p.adjustments.preset=value;p.ocr=[];p.ocrText='';});return;
        case 'adjust':{
          const range={brightness:[-100,100],contrast:[-90,100],saturation:[-100,100],sharpen:[0,100],denoise:[0,100],shadow:[0,100],deskew:[-15,15],exposure:[-200,200],gamma:[50,200],temperature:[-100,100],tint:[-100,100],highlights:[-100,100],shadows:[-100,100],lens:[-10,10]}[key];if(!range)return;
          edit(`Adjust ${key}`,p=>{p.adjustments[key]=clamp(value,...range);p.ocr=[];p.ocrText='';},{coalesce:true});return;}
        case 'reset':edit('Reset image edits',p=>{p.crop=null;p.rotation=0;p.adjustments={...DEFAULT_ADJUSTMENTS};p.ocr=[];p.ocrText='';});studio.tool='select';studio.publish();return;
        case 'apply-to-all':if(studio.page){const adjustments=clone(studio.page.adjustments),ids=studio.selection.size>1?studio.selection:null;studio.change('Apply scan adjustments',doc=>doc.pages.forEach(p=>{if(!ids||ids.has(p.id)){p.adjustments=clone(adjustments);p.ocr=[];p.ocrText='';}}));void studio.refreshThumbnails();}return;
        case 'compare':studio.compare=!!value;studio.publish();studio.scheduleRender();return;
        case 'zoom':studio.zoom=clamp(value,.25,8);studio.publish();return;
        case 'export-option':{
          const allowed=['paper','orientation','quality','dpi','margins','pageNumbers','author','subject','watermark','format'];if(!allowed.includes(key))return;
          const ranges={quality:[25,100],dpi:[72,600],margins:[0,80]};const next=ranges[key]?clamp(value,...ranges[key]):key==='pageNumbers'?!!value:String(value).slice(0,500);
          studio.change('Export settings',doc=>{doc.export[key]=next;},{render:false,coalesce:true});return;}
        case 'text-option':if(key==='text')studio.annotationText=String(value).slice(0,10000);else if(key==='size')studio.annotationSize=clamp(value,6,96);else if(key==='color'&&/^#[\da-f]{6}$/i.test(value))studio.annotationColor=value;return;
        case 'annotate':{
          if(!studio.page||!['text','ink','highlight','rectangle','redact'].includes(command.kind))return;const id=studio.page.id;
          const annotation={id:crypto.randomUUID(),kind:command.kind,color:studio.annotationColor,width:.003};
          if(command.kind==='text'){annotation.point=command.point;annotation.text=studio.annotationText;annotation.size=studio.annotationSize/595;}else annotation.points=command.points;
          const points=annotation.points||[annotation.point];if(!points?.length||points.length>20000||points.some(p=>!Array.isArray(p)||p.length!==2||p.some(v=>!Number.isFinite(v)||v<0||v>1)))throw new Error('Invalid annotation coordinates.');
          studio.change('Add annotation',doc=>{doc.pages.find(p=>p.id===id).annotations.push(annotation);});return;}
        case 'remove-annotations':edit('Remove annotations',p=>{p.annotations=[];});return;
        case 'ocr-language':case 'ocr-option':studio.ocrLanguage=String(value);return;
        case 'ocr':return studio.run('Starting text recognition…',()=>studio.recognize());
        case 'copy-text':if(studio.page?.ocrText)return navigator.clipboard.writeText(studio.page.ocrText).then(()=>{studio.status='Recognized text copied';studio.publish();}).catch(error=>studio.fail(error));return;
        case 'add-text':studio.tool='text';studio.publish();return;
        default:console.warn('Unknown Pdf Studio command',type);
      }
    }catch(error){studio.fail(error);}
  };
}
