// 同材质、同细节档、同拓扑的静态物件。表内保留每实例的世界位置、两套 UV、颜色和法线。
// 用整数纹理搬运浮点原始位。13 个分量按顶点连续排列，四个顶点恰好占十三个像素。
export const vertexSource = `
precision highp float;
precision highp int;
uniform highp usampler2D instanceData;
uniform int vertexCount;
layout(location=0) in uint rowNumber;
uvec4 readWords(uint t) {
    uint w=uint(textureSize(instanceData,0).x);
    return texelFetch(instanceData,ivec2(int(t%w),int(t/w)),0);
}
struct InstanceVertex {vec3 position; vec2 uv; vec2 light; vec3 color; vec3 normal;};
InstanceVertex instanceVertex() {
    uint base=(rowNumber*uint(vertexCount)+uint(gl_VertexID))*13u;
    uint i=base/4u;
    vec4 a=uintBitsToFloat(readWords(i));
    vec4 b=uintBitsToFloat(readWords(i+1u));
    vec4 c=uintBitsToFloat(readWords(i+2u));
    vec4 d=uintBitsToFloat(readWords(i+3u));
    uint start=base&3u;
    if(start==0u)return InstanceVertex(a.xyz,vec2(a.w,b.x),b.yz,vec3(b.w,c.xy),vec3(c.zw,d.x));
    if(start==1u)return InstanceVertex(a.yzw,b.xy,b.zw,c.xyz,vec3(c.w,d.xy));
    if(start==2u)return InstanceVertex(vec3(a.zw,b.x),b.yz,vec2(b.w,c.x),c.yzw,d.xyz);
    return InstanceVertex(vec3(a.w,b.xy),b.zw,c.xy,vec3(c.zw,d.x),d.yzw);
}`;

// 创建和释放都由空间块的所有者负责。重排可见行只更新实例编号，不搬运模型顶点。
// 调用方负责绑定程序和预留的纹理单元，传入已经按相同材质、拓扑和着色状态分好的批次。
export function upload(gl, indices, count, words, unit) {
    if (!(indices instanceof Uint32Array) || !indices.length || indices.length%3 ||
        !Number.isSafeInteger(count) || count<1 || !(words instanceof Uint32Array) ||
        !words.length || words.length%(13*count)) throw Error("实例几何长度无效");
    let max=0;
    for(const i of indices) {
        if(i>=count) throw Error("实例索引越界 "+i+"/"+count);
        if(i>max)max=i;
    }
    const rows=words.length/(13*count);
    const limit=gl.getParameter(gl.MAX_TEXTURE_SIZE);
    const pixels=Math.ceil(words.length/4);
    const height=Math.ceil(pixels/Math.min(limit,2048)), width=Math.ceil(pixels/height);
    if(height>limit || !Number.isInteger(unit) || unit<0 || unit>=gl.getParameter(gl.MAX_COMBINED_TEXTURE_IMAGE_UNITS))
        throw Error("实例纹理超出设备限制");
    const tex=gl.createTexture(), vao=gl.createVertexArray(), ids=gl.createBuffer(), order=gl.createBuffer();
    let live=true;
    function dispose(){
        if(!live)return;
        live=false;
        gl.deleteVertexArray(vao); gl.deleteBuffer(order); gl.deleteBuffer(ids); gl.deleteTexture(tex);
    }
    if(!tex||!vao||!ids||!order){dispose();throw Error("实例显存分配失败")}
    const small=max<65535;
    const data=new Uint32Array(4*width*height);
    data.set(words);
    gl.activeTexture(gl.TEXTURE0+unit); gl.bindTexture(gl.TEXTURE_2D,tex);
    gl.texParameteri(gl.TEXTURE_2D,gl.TEXTURE_MIN_FILTER,gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D,gl.TEXTURE_MAG_FILTER,gl.NEAREST);
    gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA32UI,width,height,0,gl.RGBA_INTEGER,gl.UNSIGNED_INT,data);
    gl.bindVertexArray(vao);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER,ids);
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER,small?new Uint16Array(indices):indices,gl.STATIC_DRAW);
    gl.bindBuffer(gl.ARRAY_BUFFER,order);
    gl.bufferData(gl.ARRAY_BUFFER,rows*4,gl.DYNAMIC_DRAW);
    gl.enableVertexAttribArray(0);gl.vertexAttribIPointer(0,1,gl.UNSIGNED_INT,4,0);gl.vertexAttribDivisor(0,1);
    gl.bindVertexArray(null);
    const locations=new WeakMap();
    return {
        dispose, bytes:data.byteLength+indices.length*(small?2:4)+rows*4,
        draw(program, visible, primitive=gl.TRIANGLES){
            if(!live)throw Error("实例页已经释放");
            if(!(visible instanceof Uint32Array)||visible.length>rows)throw Error("实例数量越界");
            if(!visible.length)return;
            for(const i of visible) if(i>=rows)throw Error("实例行越界 "+i);
            gl.useProgram(program);
            gl.activeTexture(gl.TEXTURE0+unit);gl.bindTexture(gl.TEXTURE_2D,tex);
            if(!locations.has(program))locations.set(program,[
                gl.getUniformLocation(program,"instanceData"),gl.getUniformLocation(program,"vertexCount")]);
            const [sampler,vertices]=locations.get(program);
            gl.uniform1i(sampler,unit);gl.uniform1i(vertices,count);
            gl.bindVertexArray(vao);
            gl.bindBuffer(gl.ARRAY_BUFFER,order);gl.bufferSubData(gl.ARRAY_BUFFER,0,visible);
            gl.drawElementsInstanced(primitive,indices.length,small?gl.UNSIGNED_SHORT:gl.UNSIGNED_INT,0,visible.length);
            gl.bindVertexArray(null);
        }
    };
}
