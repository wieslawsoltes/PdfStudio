export const MAX_IMAGE_PIXELS=24_000_000;
function browserPixelBudget(){return typeof navigator!=='undefined'&&((navigator.deviceMemory&&navigator.deviceMemory<=4)||(typeof matchMedia==='function'&&matchMedia('(pointer: coarse)').matches))?12_000_000:MAX_IMAGE_PIXELS;}
export function makeCanvas(width,height){const canvas=document.createElement('canvas');canvas.width=width;canvas.height=height;return canvas;}
export function imageDataCanvas(image){const canvas=makeCanvas(image.width,image.height);canvas.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(image.pixels),image.width,image.height),0,0);return canvas;}
export function canvasBlob(canvas,type='image/png',quality=.92){return new Promise((resolve,reject)=>canvas.toBlob(blob=>blob?resolve(blob):reject(new Error('Image encoding failed.')),type,quality));}
export async function decodeImage(blob,maxSide=0,maxPixels=browserPixelBudget()){
  let bitmap;
  try{bitmap=await createImageBitmap(blob,{imageOrientation:'from-image'});}catch{
    const url=URL.createObjectURL(blob);
    try{bitmap=await new Promise((resolve,reject)=>{const img=new Image();img.onload=()=>resolve(img);img.onerror=()=>reject(new Error('This image format cannot be decoded by this browser. Convert it to JPEG, PNG, or WebP.'));img.src=url;});}finally{URL.revokeObjectURL(url);}
  }
  const originalWidth=bitmap.width,originalHeight=bitmap.height;
  if(!originalWidth||!originalHeight){bitmap.close?.();throw new Error('Image is empty or damaged.');}
  const scale=Math.min(1,maxSide?maxSide/Math.max(originalWidth,originalHeight):1,Math.sqrt(maxPixels/(originalWidth*originalHeight)));
  const width=Math.max(1,Math.round(originalWidth*scale)),height=Math.max(1,Math.round(originalHeight*scale));
  const canvas=makeCanvas(width,height),context=canvas.getContext('2d',{willReadFrequently:true});
  context.fillStyle='#fff';context.fillRect(0,0,width,height);context.imageSmoothingEnabled=true;context.imageSmoothingQuality='high';context.drawImage(bitmap,0,0,width,height);bitmap.close?.();
  const pixels=context.getImageData(0,0,width,height).data;canvas.width=canvas.height=1;
  return {width,height,pixels,originalWidth,originalHeight};
}
export function thumbnail(image,width=130){const canvas=imageDataCanvas(image);const out=makeCanvas(width,Math.max(1,Math.round(image.height*width/image.width)));const ctx=out.getContext('2d');ctx.imageSmoothingQuality='high';ctx.drawImage(canvas,0,0,out.width,out.height);const data=ctx.getImageData(0,0,out.width,out.height);canvas.width=canvas.height=1;return {width:out.width,height:out.height,pixels:data.data};}
