// Puts a frame the compositor drew (its bytes, the runtime's: sRGB-encoded, premultiplied) on
// the texture shown: straight alpha where asked, and decoded to linear for a target that encodes
// what is written (sRGB in a Linear project), so that what it holds is the runtime's bytes.
// Each pixel from the same place: a full-screen triangle, the frame read a pixel at a time.
Shader "Hidden/Zuri/Present"
{
    SubShader
    {
        Cull Off ZWrite Off ZTest Always Blend Off
        Pass
        {
            HLSLPROGRAM
            #pragma vertex vs
            #pragma fragment fs
            #pragma target 4.5
            #pragma only_renderers metal

            Texture2D<float4> _Frame;
            float _Straight;
            float _Decode;

            float4 vs(uint id : SV_VertexID) : SV_Position
            {
                float2 p = float2((id << 1) & 2, id & 2);
                return float4(p * 2.0 - 1.0, 0.0, 1.0);
            }

            float3 Linear(float3 c)
            {
                return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);
            }

            float4 fs(float4 position : SV_Position) : SV_Target
            {
                float4 c = _Frame.Load(int3(position.xy, 0));
                if (_Straight > 0.0 && c.a > 0.0)
                {
                    c.rgb = min(c.rgb / c.a, 1.0);
                }
                if (_Decode > 0.0)
                {
                    c.rgb = Linear(c.rgb);
                }
                return c;
            }
            ENDHLSL
        }
    }
}
