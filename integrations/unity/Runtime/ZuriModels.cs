using System;
using System.Collections.Generic;
using UnityEngine;
using UnityEngine.Experimental.Rendering;
using UnityEngine.Rendering;

namespace Zuri
{
    /// <summary>
    /// Draws the 3D Models of a frame recorded with them on the GPU (<see cref="ZuriInstance.SetModelsDrawn"/>),
    /// each into a texture of its own with a depth buffer (<c>Resources/ZuriModel.shader</c>, from
    /// the WGSL every host draws models with), for <see cref="ZuriCompositor.Draw"/>: the frame has
    /// each as an image keyed as its request. The runtime places and lights their corners.
    /// </summary>
    sealed class ZuriModels : IDisposable
    {
        static readonly int ValuesId = Shader.PropertyToID("model");
        static readonly int CornersId = Shader.PropertyToID("corners");
        static readonly int PictureId = Shader.PropertyToID("picture");

        readonly ZuriFile _file;
        readonly Material _material;
        readonly Dictionary<uint, RenderTexture> _textures = new Dictionary<uint, RenderTexture>();
        readonly Dictionary<uint, Texture2D> _pictures = new Dictionary<uint, Texture2D>();
        readonly List<Texture2D> _corners = new List<Texture2D>();
        readonly List<uint> _gone = new List<uint>();
        readonly MaterialPropertyBlock _block = new MaterialPropertyBlock();
        readonly Vector4[] _values = new Vector4[1];
        readonly CommandBuffer _commands = new CommandBuffer { name = "Zuri models" };

        public ZuriModels(ZuriFile file)
        {
            _file = file;
            _material = new Material(Resources.Load<Shader>("ZuriModel")) { hideFlags = HideFlags.HideAndDontSave };
        }

        /// <summary>Whether this GPU draws models with it (its shader built for it: Metal so far).</summary>
        public static bool Supported => Resources.Load<Shader>("ZuriModel") is Shader shader && shader.isSupported;

        /// <summary>Each model's texture, by its key: premultiplied, its rows from the top, twice its box.</summary>
        public IReadOnlyDictionary<uint, RenderTexture> Textures => _textures;

        /// <summary>Draw each Model the instance's last record asks for into its texture (one not asked for lets its go).</summary>
        public void Draw(ZuriInstance instance)
        {
            int count = instance.ModelRequestCount;
            var asked = new HashSet<uint>();
            _commands.Clear();
            for (int i = 0; i < count; i++)
            {
                ZuriModelRequest r = instance.GetModelRequest(i);
                asked.Add(r.Key);
                if (!_textures.TryGetValue(r.Key, out RenderTexture texture) || texture.width != r.Width || texture.height != r.Height)
                {
                    if (texture != null)
                    {
                        ZuriAsset.DestroySafely(texture);
                    }
                    // (UNorm: the bytes as written, as the CPU's; a depth buffer of its own.)
                    texture = new RenderTexture(r.Width, r.Height, 24, GraphicsFormat.R8G8B8A8_UNorm) { filterMode = FilterMode.Point, wrapMode = TextureWrapMode.Clamp, hideFlags = HideFlags.HideAndDontSave };
                    texture.Create();
                    _textures[r.Key] = texture;
                }
                // (Its corners, 1024 texels a row, three a corner; a texture a model this frame.)
                int rows = Math.Max(1, (r.Corners.Length / 4 + 1023) / 1024);
                if (_corners.Count <= i)
                {
                    _corners.Add(null);
                }
                Texture2D corners = _corners[i];
                if (corners == null || corners.height != rows)
                {
                    if (corners != null)
                    {
                        ZuriAsset.DestroySafely(corners);
                    }
                    corners = new Texture2D(1024, rows, TextureFormat.RGBAFloat, false, true) { filterMode = FilterMode.Point, wrapMode = TextureWrapMode.Clamp, hideFlags = HideFlags.HideAndDontSave };
                    _corners[i] = corners;
                }
                var data = new float[1024 * rows * 4];
                Array.Copy(r.Corners, data, r.Corners.Length);
                corners.SetPixelData(data, 0);
                corners.Apply(false);
                // (Its picture, or none: a picture not decoded yet, its lit colors. One past the GPU's
                // textures the CPU draws.)
                Texture2D picture = r.Texture != ZuriNative.None ? PictureOf(r.Texture) : null;
                _values[0] = new Vector4(r.Width, r.Height, picture != null ? 1f : 0f, SystemInfo.graphicsUVStartsAtTop ? 1f : -1f);
                _block.SetVectorArray(ValuesId, _values);
                _block.SetTexture(CornersId, corners);
                _block.SetTexture(PictureId, picture != null ? picture : Texture2D.whiteTexture);
                _commands.SetRenderTarget(texture);
                _commands.ClearRenderTarget(true, true, Color.clear, 1f);
                _commands.DrawProcedural(Matrix4x4.identity, _material, 0, MeshTopology.Triangles, r.Corners.Length / 12, 1, _block);
            }
            Graphics.ExecuteCommandBuffer(_commands);
            ZuriShaderPaints.LetGo(_textures, asked, _gone);
        }

        // ponytail: uploaded once a file; an image set again after is not seen: upload by what
        // changed if a scene swaps a model's picture.
        Texture2D PictureOf(uint id)
        {
            if (_pictures.TryGetValue(id, out Texture2D had))
            {
                return had;
            }
            if (!_file.TryGetImagePixels(id, out byte[] pixels, out int width, out int height))
            {
                return null;
            }
            var picture = new Texture2D(width, height, TextureFormat.RGBA32, false, true) { filterMode = FilterMode.Point, wrapMode = TextureWrapMode.Clamp, hideFlags = HideFlags.HideAndDontSave };
            picture.SetPixelData(pixels, 0);
            picture.Apply(false);
            _pictures[id] = picture;
            return picture;
        }

        public void Dispose()
        {
            _commands.Release();
            var made = new List<UnityEngine.Object>(_textures.Values) { _material };
            made.AddRange(_pictures.Values);
            made.AddRange(_corners);
            foreach (UnityEngine.Object each in made)
            {
                if (each != null)
                {
                    ZuriAsset.DestroySafely(each);
                }
            }
        }
    }
}
