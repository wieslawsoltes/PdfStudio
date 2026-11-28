export function paintAnnotations(image,annotations){
  if(!annotations.length)return image;
  const canvas=document.createElement('canvas');canvas.width=image.width;canvas.height=image.height;
  const ctx=canvas.getContext('2d');ctx.putImageData(new ImageData(new Uint8ClampedArray(image.pixels),image.width,image.height),0,0);
  for(const a of annotations){
    ctx.save();ctx.strokeStyle=a.color||'#1a1a1a';ctx.fillStyle=a.color||'#1a1a1a';ctx.lineWidth=(a.width||.003)*image.width;ctx.lineJoin='round';ctx.lineCap='round';
    const points=(a.points||[]).map(([x,y])=>[x*image.width,y*image.height]);
    if(a.kind==='text'){
      ctx.font=`${(a.size||.03)*image.width}px 'DejaVu Sans', sans-serif`;ctx.textBaseline='top';
      const [x,y]=a.point||[.1,.1];for(const [i,line]of(a.text||'').split('\n').entries())ctx.fillText(line,x*image.width,y*image.height+i*(a.size||.03)*image.width*1.2);
    }else if((a.kind==='highlight'||a.kind==='rectangle'||a.kind==='redact')&&points.length>=2){
      const x=Math.min(points[0][0],points.at(-1)[0]),y=Math.min(points[0][1],points.at(-1)[1]);const w=Math.abs(points[0][0]-points.at(-1)[0]),h=Math.abs(points[0][1]-points.at(-1)[1]);
      if(a.kind==='highlight'){ctx.globalAlpha=.32;ctx.fillStyle='#ffd43b';ctx.globalCompositeOperation='multiply';ctx.fillRect(x,y,w,h);}else if(a.kind==='redact'){ctx.fillStyle='#000';ctx.fillRect(x,y,w,h);}else ctx.strokeRect(x,y,w,h);
    }else if(points.length>=2){ctx.beginPath();ctx.moveTo(...points[0]);for(const p of points.slice(1))ctx.lineTo(...p);ctx.stroke();}
    ctx.restore();
  }
  const output={width:canvas.width,height:canvas.height,pixels:ctx.getImageData(0,0,canvas.width,canvas.height).data};canvas.width=canvas.height=1;return output;
}
export function hasRedactions(page){return page.annotations.some(a=>a.kind==='redact');}
