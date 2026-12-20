// 插画源文件保持逻辑尺寸。只在显存中对齐 ASTC 块，按原始像素坐标逐点读取。
export async function preview(canvas, url, expected) {
    const response = await fetch(url);
    if (!response.ok) throw Error("无法读取已验收的 ASTC");
    const data = new Uint8Array(await response.arrayBuffer());
    const digest = await crypto.subtle.digest("SHA-256", data);
    const hash = Array.from(new Uint8Array(digest), b=>b.toString(16).padStart(2,"0")).join("");
    if (hash !== expected) throw Error("贴图与验收记录不一致");
    const size = i=>data[i]+256*data[i+1]+65536*data[i+2];
    const [bx,by] = data.subarray(4,6);
    const w = size(7), h = size(10);
    const cols = Math.ceil(w/bx), rows = Math.ceil(h/by);
    if (new DataView(data.buffer).getUint32(0,true)!==0x5ca1ab13 || data[6]!==1 || size(13)!==1 ||
        !w || !h || 16+cols*rows*16!==data.length) throw Error("ASTC 头部或数据长度异常");
    const adapter = await navigator.gpu?.requestAdapter();
    if (!adapter?.features.has("texture-compression-astc")) throw Error("设备缺少 WebGPU 或 ASTC 支持");
    const device = await adapter.requestDevice({requiredFeatures:["texture-compression-astc"]});
    device.pushErrorScope("validation");
    const extent = [cols*bx,rows*by];
    const texture = device.createTexture({
        size:extent,format:"astc-"+bx+"x"+by+"-unorm",
        usage:GPUTextureUsage.COPY_DST|GPUTextureUsage.TEXTURE_BINDING
    });
    device.queue.writeTexture({texture},data.subarray(16),{bytesPerRow:cols*16},extent);
    canvas.width = w;
    canvas.height = h;
    const format = navigator.gpu.getPreferredCanvasFormat();
    const ctx = canvas.getContext("webgpu");
    ctx.configure({device,format,alphaMode:"opaque"});
    const module = device.createShaderModule({code:
        '@group(0) @binding(0) var art: texture_2d<f32>;\n'+
        '@vertex fn vs(@builtin(vertex_index) i:u32)->@builtin(position) vec4f {\n'+
        '  let tri = array(vec2f(-1,-1),vec2f(3,-1),vec2f(-1,3)); return vec4f(tri[i],0,1); }\n'+
        '@fragment fn fs(@builtin(position) p:vec4f)->@location(0) vec4f {return textureLoad(art,vec2i(p.xy),0);}'
    });
    const pipeline = await device.createRenderPipelineAsync({
        layout:"auto", vertex:{module,entryPoint:"vs"},fragment:{module,entryPoint:"fs",targets:[{format}]}
    });
    const group = device.createBindGroup({layout:pipeline.getBindGroupLayout(0), entries:[{binding:0,resource:texture.createView()}]});
    const encoder = device.createCommandEncoder();
    const pass = encoder.beginRenderPass({colorAttachments:[{view:ctx.getCurrentTexture().createView(),
        loadOp:"clear",clearValue:[0,0,0,1],storeOp:"store"}]});
    pass.setPipeline(pipeline);
    pass.setBindGroup(0,group);
    pass.draw(3);
    pass.end();
    device.queue.submit([encoder.finish()]);
    const error = await device.popErrorScope();
    if (error) throw Error(error.message);
    await device.queue.onSubmittedWorkDone();
    return w+" × "+h+" 像素　·　ASTC "+bx+"×"+by+"　·　"+data.length.toLocaleString()+" 字节";
}
