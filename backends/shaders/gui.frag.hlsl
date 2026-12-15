#ifndef GUI_MANAGED_SRGB
#define GUI_MANAGED_SRGB 0
#endif
float4 guiLinearColor(float4 color) {
#if GUI_MANAGED_SRGB
 color.rgb=float3(color.r<=0.04045?color.r/12.92:pow((color.r+0.055)/1.055,2.4),color.g<=0.04045?color.g/12.92:pow((color.g+0.055)/1.055,2.4),color.b<=0.04045?color.b/12.92:pow((color.b+0.055)/1.055,2.4));
#endif
 return color;
}
struct Stop { float4 position; float4 color; };
struct Mask { float4 rect; float4 params; float4 kind; };
cbuffer effectsBuffer : register(b1) {
    float4 paintRect; float4 paintGeometry; float4 paintParameters; float4 maskCount;
    Stop stops[16]; Mask masks[4];
    float4 sdfRect; float4 sdfRadii; float4 sdfParameters; float4 sdfLight;
    float4 surfaceRect;float4 surfaceControl;float4 surfaceNoise;float4 surfaceGrade;
    float4 surfaceTint;float4 surfacePattern;float4 surfaceLight;float4 surfaceDistort;
    float4 filterControl;float4 filterValues;float4 filterExtra[2];
};
struct PS_INPUT {
    float4 pos : SV_POSITION; float4 col : COLOR0;
    float2 uv : TEXCOORD0; float2 logical : TEXCOORD1;
};
sampler sampler0 : register(s0);
Texture2D texture0 : register(t0);
Texture2D mask0 : register(t1);
Texture2D mask1 : register(t2);
Texture2D mask2 : register(t3);
Texture2D mask3 : register(t4);
float spread(float value, float mode) {
    if (mode < 0.5) return saturate(value);
    if (mode < 1.5) return frac(value);
    float p = value - floor(value / 2) * 2;
    return p <= 1 ? p : 2 - p;
}
float4 paintSample(float2 pos) {
    if (paintParameters.x < 0.5) return float4(1,1,1,1);
    float2 p = (pos - paintRect.xy) / (paintRect.zw - paintRect.xy) - paintGeometry.xy;
    float2 v = paintGeometry.zw;
    float t;
    if (paintParameters.x < 1.5) t = dot(p,v) / dot(v,v);
    else if (paintParameters.x < 2.5) t = length(p / v);
    else t = frac((atan2(p.y,p.x) - atan2(v.y,v.x)) / 6.28318530718 + 1);
    t = spread(t + paintParameters.z, paintParameters.y);
    int count = min((int)paintParameters.w,16);
    for (int i=1; i<count; ++i) {
        if (t <= stops[i].position.x) {
            float f = saturate((t-stops[i-1].position.x)/(stops[i].position.x-stops[i-1].position.x));
            return lerp(guiLinearColor(stops[i-1].color),guiLinearColor(stops[i].color),f);
        }
    }
    return guiLinearColor(stops[max(count-1,0)].color);
}
float4 paint(float2 pos) {
    if (paintParameters.x < 0.5) return 1;
    float2 x=ddx(pos)*0.25, y=ddy(pos)*0.25;
    float4 total=0;
    [loop] for (int i=0; i<4; ++i) {
        float4 tap=paintSample(pos+((i&1)==0 ? -x : x)+((i&2)==0 ? -y : y));
        total+=float4(tap.rgb*tap.a,tap.a);
    }
    return float4(total.rgb/max(total.a,0.000001),total.a*0.25);
}
float maskChannel(float4 value, int index) {
    return ((uint)maskCount.y & (512u << index))!=0 ? value.r : value.a;
}
float maskLinear(Texture2D tex, float2 uv, int index) {
    uint w,h; tex.GetDimensions(w,h);
    int2 last=int2(w,h)-1;
    float2 p=saturate(uv)*float2(w,h)-0.5;
    int2 b=(int2)floor(p);
    float2 f=frac(p);
    return lerp(lerp(maskChannel(tex.Load(int3(clamp(b,0,last),0)),index),maskChannel(tex.Load(int3(clamp(b+int2(1,0),0,last),0)),index),f.x),
                lerp(maskChannel(tex.Load(int3(clamp(b+int2(0,1),0,last),0)),index),maskChannel(tex.Load(int3(clamp(b+1,0,last),0)),index),f.x),f.y);
}
float sampleMask(int index, float2 uv) {
    if (((uint)maskCount.y & (16u << index))!=0) {
        if (index == 0) {return maskLinear(mask0,uv,index);}
        if (index == 1) {return maskLinear(mask1,uv,index);}
        if (index == 2) {return maskLinear(mask2,uv,index);}
        if (index == 3) {return maskLinear(mask3,uv,index);}
    }
    if (index == 0) return maskChannel(mask0.SampleLevel(sampler0,uv,0),index);
    if (index == 1) return maskChannel(mask1.SampleLevel(sampler0,uv,0),index);
    if (index == 2) return maskChannel(mask2.SampleLevel(sampler0,uv,0),index);
    return maskChannel(mask3.SampleLevel(sampler0,uv,0),index);
}

// Circular per-corner SDF and its outward normal, in logical pixels.
float3 shapeDistance(float2 pos) {
    float2 p = pos - (sdfRect.xy + sdfRect.zw) * 0.5;
    float radius = p.y < 0 ? (p.x < 0 ? sdfRadii.x : sdfRadii.y)
                               : (p.x < 0 ? sdfRadii.w : sdfRadii.z);
    float2 q = abs(p) - (sdfRect.zw - sdfRect.xy) * 0.5 + radius;
    float2 outside = max(q,0);
    float len = length(outside);
    float2 normal = len > 0.000001 ? outside / max(len,0.000001)
        : (q.x > q.y ? float2(1,0) : float2(0,1));
    normal *= float2(p.x < 0 ? -1 : 1, p.y < 0 ? -1 : 1);
    return float3(len + min(max(q.x,q.y),0) - radius, normal);
}
float covered(float distance, float aa) {
    return sdfLight.w > 0.5 ? saturate(0.5 - distance / aa) : (distance <= 0 ? 1 : 0);
}
float strokeBand(float d, float width, float aa) {
    return saturate(0.5+(width*0.5-d)/aa)-saturate(0.5+(-width*0.5-d)/aa);
}
float2 curvePoint(float2 a, float2 b, float2 c, float2 d, float t) {
    return ((a*t+b)*t+c)*t+d;
}
float primitiveCoverage(float2 pos, float aa) {
    float4 r = sdfRect;
    float4 q = sdfRadii;
    float mode = sdfParameters.x;
    float width = sdfParameters.y;
    float2 p = pos-r.xy;
    if (mode < 6.5) {
        float2 axis = r.zw-r.xy;
        float len = max(length(axis),0.000001);
        float2 v = axis/len;
        float along = dot(p,v);
        float across = dot(p,float2(-v.y,v.x));
        return strokeBand(across,width,aa)*strokeBand(along-len*0.5,len,aa);
    }
    if (mode < 7.5) {
        float dist = length(p);
        float alpha = saturate(0.5+(r.z-dist)/aa);
        if (r.w>0.0) {alpha -= saturate(0.5+(r.w-dist)/aa);}
        if (width>0.5) {
            float u = dot(p,float2(-q.y,q.x));
            float v = dot(p,float2(q.w,-q.z));
            float edge = min(u,v);
            if (width>1.5) {edge=max(u,v);}
            alpha *= saturate(0.5+edge/aa);
        }
        return alpha;
    }
    if (mode>8.5) {
        float2 points[5] = {r.xy,r.zw,q.xy,q.zw,sdfLight.xy};
        int count = clamp(int(sdfParameters.z),2,5);
        bool closed = sdfLight.z>0.5;
        float cap = sdfParameters.w;
        int steps = closed ? count : count-1;
        float alpha = 0.0;
        [loop] for (int k=0; k<steps; k++) {
            float2 axis = points[(k+1)%count]-points[k];
            float len = max(length(axis),0.000001);
            float2 dir = axis/len;
            float2 local = pos-points[k];
            float along = dot(local,dir);
            float across = dot(local,float2(-dir.y,dir.x));
            bool startFlat = !closed && k==0 && cap<1.5;
            bool endFlat = !closed && k==steps-1 && cap<1.5;
            float extra = cap>0.5 ? width*0.5 : 0.0;
            float past = 0.0;
            float edge = 1.0;
            if (startFlat) {edge=saturate(0.5+(along+extra)/aa);}
            else {past=max(-along,0.0);}
            if (endFlat) {edge=min(edge,saturate(0.5+(len+extra-along)/aa));}
            else {past=max(past,along-len);}
            if (startFlat && endFlat) {edge=strokeBand(along-len*0.5,len+2.0*extra,aa);}
            alpha=max(alpha,edge*strokeBand(length(float2(across,past)),width,aa));
        }
        return alpha;
    }
    float2 d = r.xy-pos;
    float2 c = 3.0*(r.zw-r.xy);
    float2 b = 3.0*(q.xy-r.zw)-c;
    float2 a = q.zw-r.xy-b-c;
    float best = dot(d,d);
    float t = 0.0;
    float2 prev = d;
    [loop] for (int i=1; i<=16; i++) {
        float2 next = curvePoint(a,b,c,d,float(i)/16.0);
        float2 chord = next-prev;
        float fraction = saturate(-dot(prev,chord)/max(dot(chord,chord),0.0000001));
        float candidate = (float(i-1)+fraction)/16.0;
        float2 delta = curvePoint(a,b,c,d,candidate);
        float dist2 = dot(delta,delta);
        if (dist2<best) {best=dist2; t=candidate;}
        prev=next;
    }
    [loop] for (int j=0; j<5; j++) {
        float2 v = curvePoint(a,b,c,d,t);
        float2 tangent = (3.0*a*t+2.0*b)*t+c;
        float denom = dot(tangent,tangent)+dot(v,6.0*a*t+2.0*b);
        if (denom>0.0000001) {
            float candidate = saturate(t-dot(v,tangent)/denom);
            float2 delta = curvePoint(a,b,c,d,candidate);
            if (dot(delta,delta)<=best) {best=dot(delta,delta); t=candidate;}
        }
    }
    float cap = sdfParameters.z;
    if (cap<1.5) {
        float2 axis = c;
        float2 offset = p;
        if (t>0.5) {axis=3.0*(q.xy-q.zw); offset=pos-q.zw;}
        if (dot(axis,axis)<0.0000001) {
            axis=q.xy-r.xy;
            if (t>0.5) {axis=r.zw-q.zw;}
        }
        if (dot(axis,axis)<0.0000001) {
            axis=q.zw-r.xy;
            if (t>0.5) {axis=-axis;}
        }
        float2 dir = axis/max(length(axis),0.000001);
        float along = dot(offset,dir);
        float capExtra = 0.0;
        if (cap>0.5) {capExtra=width*0.5;}
        if (t==0.0 || t==1.0 || (abs(along)<aa && length(offset)<width*0.5+aa)) {
            float across = dot(offset,float2(-dir.y,dir.x));
            return strokeBand(across,width,aa)*saturate(0.5+(along+capExtra)/aa);
        }
    }
    return strokeBand(sqrt(best),width,aa);
}
float shapeCoverage(float2 pos) {
    if (sdfParameters.x>9.5) {
        float d=shapeDistance(pos).x-sdfParameters.y;
        float halfPixel=length(ddx(pos))*0.5;
        float width=max(sdfParameters.w,0.000001);
        return 1-smoothstep(min(0,width*0.5-halfPixel),max(width,width*0.5+halfPixel),d);
    }
    if (sdfParameters.x>5.5) return primitiveCoverage(pos,max(length(ddx(pos)),0.000001));
    float mode = sdfParameters.x;
    if (mode < 0.5) return 1;
    float3 distanceNormal = shapeDistance(pos);
    float d = distanceNormal.x;
    // Euclidean derivative length gives one physical pixel at every orientation.
    float aa = max(length(float2(ddx(d),ddy(d))),0.000001);
    if (mode < 1.5) return covered(d,aa);
    if (mode < 2.5) {
        float width = sdfParameters.y;
        float high = sdfParameters.z < 0.5 ? 0 : (sdfParameters.z < 1.5 ? width * 0.5 : width);
        return max(covered(d-high,aa)-covered(d-high+width,aa),0);
    }
    if (mode < 4.5) {
        float reach = max(sdfParameters.w,0.000001);
        float distance = mode < 3.5 ? max(d,0) : abs(d);
        // Subtract the cutoff value: zero at six reaches, no rectangular seam.
        return saturate((exp(-distance/reach)-exp(-6.0))/(1-exp(-6.0)));
    }
    float band = max(covered(d,aa)-covered(d+sdfParameters.y,aa),0);
    return band * pow(saturate(dot(distanceNormal.yz,sdfLight.xy)),sdfLight.z);
}
float reveal(Mask m, float2 pos) {
    float2 p = (pos-m.rect.xy)/(m.rect.zw-m.rect.xy);
    float t = p.x;
    if (m.kind.x < 3.5) t = p.x;
    else if (m.kind.x < 4.5) t = 1-p.x;
    else if (m.kind.x < 5.5) t = p.y;
    else if (m.kind.x < 6.5) t = 1-p.y;
    else t = length((p-0.5)*2)/1.41421356237;
    float progress = m.params.x;
    float a;
    if (progress <= 0) a = 0;
    else if (progress >= 1) a = 1;
    else if (m.params.y <= 0) a = t <= progress ? 1 : 0;
    else {
        // Feather starts outside at progress=0 and ends outside at progress=1.
        float edge = lerp(-m.params.y*0.5,1+m.params.y*0.5,progress);
        a = 1-smoothstep(edge-m.params.y*0.5,edge+m.params.y*0.5,t);
    }
    a = m.params.z > 0.5 ? 1-a : a;
    return all(p >= 0) && all(p <= 1) ? a : 0;
}

float4 filtered(float2 uv);
float4 guiInputColor(float4 color, uint bit) {
    if (((uint)maskCount.y & (bit==1u ? 256u : 4096u))!=0) return float4(1,1,1,color.r);
    if (((uint)maskCount.y & bit)!=0) color.rgb = color.a>0 ? color.rgb/color.a : 0;
    return color;
}
float2 warped(float2 uv,float2 pos);
float4 surfaceColor(float4 input,float2 uv,float2 pos,float4 modulation);
float4 main(PS_INPUT input) : SV_Target {
    if (maskCount.z>0.5) clip(shapeCoverage(input.logical)-0.5);
    float2 uv=warped(input.uv,input.logical);
    float4 painting=paint(input.logical);
    float4 color = surfaceColor(input.col*filtered(uv)*painting,uv,input.logical,input.col*painting);
    color.a *= shapeCoverage(input.logical);
    int count = min((int)maskCount.x,4);
    for (int i=0; i<count; ++i) {
        Mask m = masks[i];
        if (m.kind.x < 1.5) {
            float2 p = (input.logical-m.rect.xy)/(m.rect.zw-m.rect.xy);
            float inside = all(p >= 0) && all(p <= 1) ? 1 : 0;
            color.a *= inside * sampleMask(i,lerp(m.params.xy,m.params.zw,saturate(p)));
        } else if (m.kind.x < 2.5) {
            float2 d = m.rect.zw-m.rect.xy;
            float t = saturate(dot(input.logical-m.rect.xy,d)/dot(d,d));
            color.a *= lerp(m.params.x,m.params.y,t);
        } else {
            color.a *= reveal(m,input.logical);
        }
    }
    if (((uint)maskCount.y & 2)!=0) color.rgb *= color.a;
    return color;
}
