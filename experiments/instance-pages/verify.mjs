import {upload, vertexSource} from "./geometry.mjs";

// 按共享索引画三角形，再用同一顶点取数函数把被引用的点写入四张整数附件。逐位回读。
export function verify(gl, bytes) {
    function compile(type,source){
        const sh=gl.createShader(type);gl.shaderSource(sh,source);gl.compileShader(sh);
        if(!gl.getShaderParameter(sh,gl.COMPILE_STATUS))throw Error(gl.getShaderInfoLog(sh));
        return sh;
    }
    const p=gl.createProgram();
    const vs=compile(gl.VERTEX_SHADER,`#version 300 es
${vertexSource}
flat out uvec4 first,second,third,fourth;
uniform int cols;
uniform int lines;
uniform bool inspect;
void main(){
    InstanceVertex v=instanceVertex();
    first=floatBitsToUint(vec4(v.position,v.uv.x));
    second=floatBitsToUint(vec4(v.uv.y,v.light,v.color.r));
    third=floatBitsToUint(vec4(v.color.gb,v.normal.xy));
    fourth=uvec4(floatBitsToUint(v.normal.z),rowNumber,uint(gl_VertexID),1u);
    int t=gl_InstanceID*vertexCount+gl_VertexID;
    vec2 uv=(vec2(t%cols,t/cols)+0.5)/vec2(cols,lines);
    gl_PointSize=1.;
    gl_Position=inspect?vec4(uv*2.-1.,0.,1.):vec4(v.position.x/450.-1.,v.position.z/450.+1.,0.,1.);
}`);
    const fs=compile(gl.FRAGMENT_SHADER,`#version 300 es
precision highp int;
flat in uvec4 first,second,third,fourth;
layout(location=0) out uvec4 a;
layout(location=1) out uvec4 b;
layout(location=2) out uvec4 c;
layout(location=3) out uvec4 d;
void main(){a=first;b=second;c=third;d=fourth;}`);
    gl.attachShader(p,vs); gl.attachShader(p,fs);gl.linkProgram(p);
    if(!gl.getProgramParameter(p,gl.LINK_STATUS))throw Error(gl.getProgramInfoLog(p));
    gl.deleteShader(vs); gl.deleteShader(fs);gl.useProgram(p);
    const fb=gl.createFramebuffer();gl.bindFramebuffer(gl.FRAMEBUFFER,fb);
    const slots=[gl.COLOR_ATTACHMENT0,gl.COLOR_ATTACHMENT1,gl.COLOR_ATTACHMENT2,gl.COLOR_ATTACHMENT3];
    const attachments=slots.map(()=>gl.createTexture());
    const words=new Uint32Array(bytes);
    let pos=0,groups=0,instances=0,vertices=0,storage=0;
    function check(){
        const e=gl.getError();if(e)throw Error("WebGL "+e+" 组 "+groups);
    }
    while(pos<words.length){
        const n=words[pos++], r=words[pos++], m=words[pos++];
        if(!n || r<2 || !m || pos+m+13*n*r>words.length)throw Error("实例组头无效");
        const ids=words.subarray(pos,pos+m);pos+=m;
        const src=words.subarray(pos,pos+13*n*r);pos+=src.length;
        const w=Math.min(n*r,1024), h=Math.ceil(n*r/w);
        gl.activeTexture(gl.TEXTURE0);
        for(let k=0;k<slots.length;++k){
            gl.bindTexture(gl.TEXTURE_2D,attachments[k]);
            gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA32UI,w,h,0,gl.RGBA_INTEGER,gl.UNSIGNED_INT,null);
            gl.framebufferTexture2D(gl.FRAMEBUFFER,slots[k],gl.TEXTURE_2D,attachments[k],0);
        }
        gl.drawBuffers(slots);
        if(gl.checkFramebufferStatus(gl.FRAMEBUFFER)!==gl.FRAMEBUFFER_COMPLETE)throw Error("整数附件不完整");
        gl.viewport(0,0,w,h);
        gl.uniform1i(gl.getUniformLocation(p,"cols"),w);
        gl.uniform1i(gl.getUniformLocation(p,"lines"),h);
        const page=upload(gl,ids,n,src,1);storage+=page.bytes;
        const order=Uint32Array.from({length:r},(_,i)=>r-1-i);
        gl.uniform1i(gl.getUniformLocation(p,"inspect"),0);
        page.draw(p,order);check();
        gl.uniform1i(gl.getUniformLocation(p,"inspect"),1);
        for(const active of [order, order.filter((_,i)=>i%2===0)]){
            for(let k=0;k<4;k++)gl.clearBufferuiv(gl.COLOR,k,new Uint32Array(4).fill(0xffffffff));
            page.draw(p,active,gl.POINTS);check();
            const got=new Uint32Array(w*h*4);
            for(let k=0;k<4;++k){
                gl.readBuffer(slots[k]);
                gl.readPixels(0,0,w,h,gl.RGBA_INTEGER,gl.UNSIGNED_INT,got);check();
                for(let t=0;t<n*r;++t){
                    if(t>=active.length*n){
                        if(got[t*4]!==0xffffffff)throw Error("剔除后的实例仍有输出");
                        continue;
                    }
                    const row=active[Math.floor(t/n)], v=t%n;
                    for(let i=0;i<4;++i){
                        const c=k*4+i;
                        const expected=c<13?src[(row*n+v)*13+c]:(c===13?row:c===14?v:1);
                        if(got[t*4+i]!==expected)throw Error("实例顶点位不同 "+[groups,row,v,c,expected,got[t*4+i]]);
                    }
                }
            }
        }
        let rejected=false;
        try{page.draw(p,new Uint32Array([r]))}catch(error){rejected=error.message.includes("实例行越界")}
        if(!rejected)throw Error("越界的实例行未被拒绝");
        page.dispose();groups++;instances+=r;vertices+=n*r;
    }
    for(const t of attachments)gl.deleteTexture(t);
    gl.deleteFramebuffer(fb);gl.deleteProgram(p);check();
    return {groups,instances,vertices,storage};
}
