import init, { detect, process_image, skew } from './engine/pdf_studio_wasm.js';
const ready=init();
self.onmessage=async({data})=>{
  const {id,operation,pixels,width,height,settings={}}=data;
  try{
    await ready;
    if(operation==='ready'){self.postMessage({id,result:true});return;}
    const input=new Uint8Array(pixels);
    if(operation==='detect'){self.postMessage({id,result:JSON.parse(detect(input,width,height,JSON.stringify(settings)))});return;}
    if(operation==='skew'){self.postMessage({id,result:JSON.parse(skew(input,width,height,15))});return;}
    const output=process_image(input,width,height,JSON.stringify(settings));
    try{const result={width:output.width,height:output.height,pixels:output.take_pixels()};self.postMessage({id,result},[result.pixels.buffer]);}finally{output.free();}
  }catch(error){self.postMessage({id,error:String(error?.message||error)});}
};
