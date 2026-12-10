using System;
using System.Collections.Generic;
using Unity.Collections.LowLevel.Unsafe;
using UnityEngine;
using UnityEngine.Experimental.Rendering;
using UnityEngine.Rendering;

namespace Zuri
{
    /// <summary>
    /// Draws an instance's shader paints with the shaders the importer made of its file's
    /// (<see cref="ZuriAsset"/>; Unity compiles none at run time), each into a texture of its own
    /// of the size asked. For the GPU's compositor they are written premultiplied and stay on the
    /// GPU (<see cref="Textures"/>); for the CPU they are written straight and read back, so they
    /// show a frame or so late. A paint whose shader this GPU does not run shows its own color.
    /// </summary>
    sealed unsafe class ZuriShaderPaints : IDisposable
    {
        static readonly int ValuesId = Shader.PropertyToID("zuri_values");

        readonly ZuriAsset _asset;
        readonly Dictionary<uint, Material> _materials = new Dictionary<uint, Material>();
        readonly Dictionary<uint, RenderTexture> _textures = new Dictionary<uint, RenderTexture>();
        readonly HashSet<uint> _reading = new HashSet<uint>(), _asked = new HashSet<uint>();
        readonly List<uint> _gone = new List<uint>();
        readonly MaterialPropertyBlock _block = new MaterialPropertyBlock();
        readonly Vector4[] _values = new Vector4[2];
        readonly CommandBuffer _commands = new CommandBuffer { name = "Zuri shader paints" };
        bool _disposed;

        public ZuriShaderPaints(ZuriAsset asset)
        {
            _asset = asset;
#if UNITY_EDITOR
            // (A variant the editor compiles in the background would draw nothing at first.)
            UnityEditor.ShaderUtil.SetAsyncCompilation(_commands, false);
#endif
        }

        /// <summary>Each paint drawn on the GPU, by its ShaderPaint: premultiplied, its rows from the top.</summary>
        public IReadOnlyDictionary<uint, RenderTexture> Textures => _textures;

        /// <summary>
        /// Draws the paints the instance's last render or record saw. On the GPU (for a compositor)
        /// each is said to be drawn there; true where one's texture is made anew, which a frame
        /// recorded before has in its own color: record it again. For the CPU each is read back
        /// and handed to the instance, which then renders again.
        /// </summary>
        public bool Draw(ZuriInstance instance, bool onGpu)
        {
            bool made = false;
            _asked.Clear();
            _commands.Clear();
#if UNITY_EDITOR
            UnityEditor.ShaderUtil.SetAsyncCompilation(_commands, false);
#endif
            int count = instance.ShaderRequestCount;
            for (int i = 0; i < count; i++)
            {
                ZuriShaderRequest r = instance.GetShaderRequest(i);
                _asked.Add(r.Paint);
                Material material = MaterialOf(r.Asset);
                // (One read back at a time a paint: the next is asked for once it is in. Where nothing
                // is read back, the CPU's frame has the paint's own color.)
                if (material == null || r.Width <= 0 || r.Height <= 0 || !onGpu && (_reading.Contains(r.Paint) || !SystemInfo.supportsAsyncGPUReadback))
                {
                    continue;
                }
                bool fresh = !_textures.TryGetValue(r.Paint, out RenderTexture texture) || texture.width != r.Width || texture.height != r.Height;
                if (fresh)
                {
                    if (texture != null)
                    {
                        ZuriAsset.DestroySafely(texture);
                    }
                    // (UNorm: the shader's values are the bytes, sRGB-encoded as the runtime's colors.)
                    texture = new RenderTexture(r.Width, r.Height, 0, GraphicsFormat.R8G8B8A8_UNorm)
                    {
                        filterMode = FilterMode.Point,
                        wrapMode = TextureWrapMode.Clamp,
                        hideFlags = HideFlags.HideAndDontSave,
                    };
                    texture.Create();
                    _textures[r.Paint] = texture;
                    made = true;
                }
                _commands.SetRenderTarget(texture);
                if (fresh)
                {
                    // (Nothing undefined handed on where a draw does not run: a variant that failed.)
                    _commands.ClearRenderTarget(false, true, Color.clear);
                }
                _values[0] = new Vector4(r.Width, r.Height, r.Time, 0f);
                _values[1] = new Vector4(r.P0, r.P1, r.P2, r.P3);
                _block.SetVectorArray(ValuesId, _values);
                // (The block's values are copied as the draw is recorded. The rows from the top: the
                // fragment's row, as SV_Position has it, is the texture's row on every API.)
                _commands.DrawProcedural(Matrix4x4.identity, material, onGpu ? 1 : 0, MeshTopology.Triangles, 3, 1, _block);
                if (onGpu)
                {
                    instance.SetShaderDrawn(r.Paint, r.Width, r.Height);
                }
                else
                {
                    uint paint = r.Paint;
                    int width = r.Width, height = r.Height;
                    _reading.Add(paint);
                    _commands.RequestAsyncReadback(texture, 0, TextureFormat.RGBA32, read =>
                    {
                        _reading.Remove(paint);
                        if (!_disposed && !read.hasError)
                        {
                            var data = read.GetData<byte>();
                            instance.SetShaderTexture(paint, width, height, new ReadOnlySpan<byte>(NativeArrayUnsafeUtility.GetUnsafeReadOnlyPtr(data), data.Length));
                        }
                    });
                }
            }
            Graphics.ExecuteCommandBuffer(_commands);
            // (A paint not asked for, out of sight, lets its texture go.)
            LetGo(_textures, _asked, _gone);
            return made;
        }

        /// <summary>Let each texture whose key was not <paramref name="asked"/> for go (<paramref name="gone"/>: room for their keys).</summary>
        internal static void LetGo(Dictionary<uint, RenderTexture> textures, HashSet<uint> asked, List<uint> gone)
        {
            gone.Clear();
            foreach (uint key in textures.Keys)
            {
                if (!asked.Contains(key))
                {
                    gone.Add(key);
                }
            }
            foreach (uint key in gone)
            {
                ZuriAsset.DestroySafely(textures[key]);
                textures.Remove(key);
            }
        }

        Material MaterialOf(uint asset)
        {
            if (!_materials.TryGetValue(asset, out Material material))
            {
                Shader shader = _asset.ShaderOf(asset);
                material = shader != null ? new Material(shader) { hideFlags = HideFlags.HideAndDontSave } : null;
                _materials[asset] = material;
            }
            return material;
        }

        public void Dispose()
        {
            _disposed = true;
            _commands.Release();
            foreach (RenderTexture texture in _textures.Values)
            {
                ZuriAsset.DestroySafely(texture);
            }
            foreach (Material material in _materials.Values)
            {
                if (material != null)
                {
                    ZuriAsset.DestroySafely(material);
                }
            }
        }

        /// <summary>
        /// The ShaderLab the importer makes of a shader asset's HLSL (<see cref="ZuriFile.GetShaderHlsl"/>):
        /// a full-screen triangle, then the paint's fragment entry; pass 0 writes it straight (to read
        /// back), pass 1 premultiplied (for the compositor, which samples it as the CPU's images).
        /// </summary>
        internal static string ShaderLab(string hlsl, string name)
        {
            string Pass(string pass, string blend) =>
                "        Pass\n        {\n            Name \"" + pass + "\"\n            Blend " + blend + "\n            HLSLPROGRAM\n            #pragma vertex zuri_vertex\n            #pragma fragment zuri_fragment\n            ENDHLSL\n        }\n";
            return "Shader \"" + name + "\"\n{\n    SubShader\n    {\n        Cull Off ZWrite Off ZTest Always\n        HLSLINCLUDE\n        #pragma target 3.5\n"
                + hlsl
                + "\nfloat4 zuri_vertex(uint id : SV_VertexID) : SV_Position\n{\n    float2 p = float2((id << 1) & 2, id & 2);\n    return float4(p * 2.0 - 1.0, 0.0, 1.0);\n}\n        ENDHLSL\n"
                + Pass("Straight", "Off")
                + Pass("Premultiplied", "SrcAlpha Zero, One Zero")
                + "    }\n}\n";
        }
    }
}
