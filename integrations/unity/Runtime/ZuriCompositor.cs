using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using UnityEngine;
using UnityEngine.Experimental.Rendering;
using UnityEngine.Rendering;

namespace Zuri
{
    /// <summary>
    /// Draws frames recorded as streams (<see cref="ZuriInstance.Record"/>) into a
    /// <see cref="RenderTexture"/> on the GPU: a fill's coverage is the runtime's, its paint (a
    /// color, a gradient's colors, an image) shaded by the runtime's own shader
    /// (<c>Resources/ZuriCompositor.shader</c>, naga's HLSL of the one every host draws with) and
    /// laid over what is there, by its blend mode as the runtime's. What it draws is the CPU's
    /// <see cref="ZuriInstance.Render"/> within a level or two: its bytes, sRGB-encoded as they
    /// are, premultiplied (or straight, asked), the frame's first row its top (sample it with a
    /// flipped V, as the player's texture).
    /// </summary>
    public sealed unsafe class ZuriCompositor : IDisposable
    {
        // The shader's values: nine vec4s in Paint's order, its whole numbers as float values (36 words).
        const int PaintBytes = 144;

        // (Each draw's own, through a property block: nothing global a project's shaders would see.)
        static readonly int AlphaId = Shader.PropertyToID("alpha");
        static readonly int RampId = Shader.PropertyToID("ramp");
        static readonly int ImageId = Shader.PropertyToID("image");
        static readonly int UnderId = Shader.PropertyToID("under");
        static readonly int RunsId = Shader.PropertyToID("runs");
        static readonly int PaintId = Shader.PropertyToID("ZuriPaint");
        static readonly int FrameId = Shader.PropertyToID("_Frame");
        static readonly int StraightId = Shader.PropertyToID("_Straight");
        static readonly int DecodeId = Shader.PropertyToID("_Decode");

        readonly Material _material, _present;
        readonly CommandBuffer _commands = new CommandBuffer { name = "Zuri" };
        readonly MaterialPropertyBlock _properties = new MaterialPropertyBlock();
        readonly List<Texture2D> _images = new List<Texture2D>();
        readonly List<(int w, int h, uint shader)> _sizes = new List<(int, int, uint)>();
        Texture2D _alpha, _ramps, _runs;
        RenderTexture _under, _frame;
        GraphicsBuffer _paints;
        byte[] _paintBytes = Array.Empty<byte>();

        /// <summary>
        /// Whether this GPU draws with it: shader model 4.5, procedural instanced draws, a constant
        /// buffer bound at an offset, and its shader (built for Metal alone so far: the others are
        /// not tried yet).
        /// </summary>
        // (Worked out once it is yes; a no again each time, as a shader not imported yet says no.)
        public static bool Supported => _supported == true || (_supported =
            SystemInfo.graphicsShaderLevel >= 45
            && SystemInfo.supportsInstancing
            && SystemInfo.supportsSetConstantBuffer
            && SystemInfo.constantBufferOffsetAlignment > 0
            && Resources.Load<Shader>("ZuriCompositor") is Shader shader
            && shader.isSupported
            && Resources.Load<Shader>("ZuriPresent") is Shader present
            && present.isSupported) == true;

        static bool? _supported;

        public ZuriCompositor()
        {
            Shader Find(string name) => Resources.Load<Shader>(name) ?? throw new InvalidOperationException("Zuri: the compositor's shader (Resources/" + name + ") is missing");
            _material = new Material(Find("ZuriCompositor")) { hideFlags = HideFlags.HideAndDontSave };
            _present = new Material(Find("ZuriPresent")) { hideFlags = HideFlags.HideAndDontSave };
        }

        /// <summary>
        /// Draw <paramref name="stream"/> into <paramref name="target"/> (its size, 8 bits a channel:
        /// UNorm, or sRGB, which then holds the same bytes) over <paramref name="background"/>
        /// (premultiplied, its values the bytes / 255), premultiplied or, with
        /// <paramref name="straight"/>, straight. False, and nothing drawn, where it cannot draw it as
        /// the runtime would: a GPU it does not draw on, a target of another format or multisampled,
        /// a stream of another size, or past what the GPU holds, or a shader paint drawn on the GPU
        /// (<see cref="ZuriInstance.SetShaderDrawn"/>) that is not in <paramref name="shaders"/>: its
        /// texture by ShaderPaint, premultiplied, of the size its request asked.
        /// </summary>
        public bool Draw(ReadOnlySpan<byte> stream, RenderTexture target, Color background = default, bool straight = false, IReadOnlyDictionary<uint, RenderTexture> shaders = null)
        {
            ReadOnlySpan<uint> u = MemoryMarshal.Cast<byte, uint>(stream);
            ReadOnlySpan<float> f = MemoryMarshal.Cast<byte, float>(stream);
            if (u.Length < 7 || target == null || !Supported || target.antiAliasing > 1)
            {
                return false;
            }
            GraphicsFormat format = target.graphicsFormat;
            bool srgb = format == GraphicsFormat.R8G8B8A8_SRGB || format == GraphicsFormat.B8G8R8A8_SRGB;
            if (!srgb && format != GraphicsFormat.R8G8B8A8_UNorm && format != GraphicsFormat.B8G8R8A8_UNorm)
            {
                return false;
            }
            // (Drawn as the bytes are: straight into a UNorm target, else into a frame of its own
            // put on the target as asked: blended from bytes, as the runtime blends, whatever the
            // target does with what is written. An sRGB target encodes it only in a Linear project.)
            bool decode = srgb && QualitySettings.activeColorSpace == ColorSpace.Linear;
            bool direct = !straight && !srgb;
            int width = (int)u[0], height = (int)u[1], fills = (int)u[2], stops = (int)u[3], runs = (int)u[4], alphaBytes = (int)u[5], images = (int)u[6];
            if (width != target.width || height != target.height)
            {
                return false;
            }
            // Where each part begins (raster::Stream::encode): the fills, 28 words each; the stops,
            // 2 each; the ramps, 2048 bytes a gradient; the runs, 4 words each; the alpha bytes,
            // padded to a word; the images, 3 words each and their pixels.
            int gradients = 0;
            for (int k = 0; k < fills; k++)
            {
                uint kind = u[7 + k * 28];
                gradients += kind == 1 || kind == 2 ? 1 : 0;
            }
            int rampsAt = (7 + fills * 28 + stops * 2) * 4;
            int runsAt = rampsAt / 4 + gradients * 512;
            int alphaAt = (runsAt + runs * 4) * 4;
            int imagesAt = alphaAt + (alphaBytes + 3) / 4 * 4;

            // (No more than the GPU holds.)
            int most = SystemInfo.maxTextureSize;
            int rows = Math.Max(1, (alphaBytes + 2047) / 2048), lines = Math.Max(1, (runs + 511) / 512);
            if (rows > most || lines > most || gradients > most)
            {
                return false;
            }
            // (Their bytes as they are: the shader puts whole numbers together from them, as no
            // integer texture is made everywhere: Unity on Metal makes none. Ramps 512 texels a
            // gradient, runs 512 a row.)
            Upload(ref _alpha, 2048, rows, GraphicsFormat.R8_UNorm, stream, alphaAt, alphaBytes);
            Upload(ref _ramps, 512, Math.Max(1, gradients), GraphicsFormat.R8G8B8A8_UNorm, stream, rampsAt, gradients * 2048);
            Upload(ref _runs, 2048, lines, GraphicsFormat.R8G8B8A8_UNorm, stream, runsAt * 4, runs * 16);
            // (Each image's size, and the ShaderPaint + 1 of one drawn on the GPU: no pixels.)
            List<(int w, int h, uint shader)> sizes = _sizes;
            sizes.Clear();
            int at = imagesAt;
            for (int k = 0; k < images; k++)
            {
                int w = (int)u[at / 4], h = (int)u[at / 4 + 1];
                uint shader = u[at / 4 + 2];
                int size = shader != 0 ? 0 : w * h * 4;
                sizes.Add((w, h, shader));
                if (w > most || h > most)
                {
                    return false;
                }
                if (_images.Count <= k)
                {
                    _images.Add(null);
                }
                if (shader != 0)
                {
                    if (shaders == null || !shaders.TryGetValue(shader - 1, out RenderTexture shaded) || shaded.width != w || shaded.height != h)
                    {
                        return false;
                    }
                    at += 12;
                    continue;
                }
                Texture2D image = _images[k];
                Upload(ref image, Math.Max(w, 1), Math.Max(h, 1), GraphicsFormat.R8G8B8A8_UNorm, stream, at + 12, size);
                _images[k] = image;
                at += 12 + size;
            }

            // Each fill's Paint, at the GPU's alignment of a constant buffer's offset.
            int stride = (PaintBytes + SystemInfo.constantBufferOffsetAlignment - 1) / SystemInfo.constantBufferOffsetAlignment * SystemInfo.constantBufferOffsetAlignment;
            int needed = Math.Max(fills, 1) * stride;
            if (_paints == null || _paintBytes.Length < needed)
            {
                _paints?.Release();
                _paints = new GraphicsBuffer(GraphicsBuffer.Target.Constant, needed / 16, 16);
                _paintBytes = new byte[needed];
            }
            Array.Clear(_paintBytes, 0, _paintBytes.Length);
            Span<float> pf = MemoryMarshal.Cast<byte, float>(_paintBytes);
            int ramp = 0;
            for (int k = 0; k < fills; k++)
            {
                int w = 7 + k * 28, p = k * stride / 4;
                uint kind = u[w];
                // The frame's size; its first row its top (y_down), at clip space's top or bottom
                // as the GPU's target has it (y_clip).
                (pf[p], pf[p + 1], pf[p + 2], pf[p + 3]) = (width, height, 1f, kind);
                pf[p + 35] = SystemInfo.graphicsUVStartsAtTop ? 1f : -1f;
                pf[p + 23] = Mathf.Clamp01(f[w + 4]);
                (pf[p + 33], pf[p + 34]) = (u[w + 3], u[w + 1]);
                if (kind == 0)
                {
                    // (A solid's color as painted: premultiplied bytes r, g, b, a.)
                    uint c = u[w + 7];
                    (pf[p + 4], pf[p + 5], pf[p + 6], pf[p + 7]) = ((c & 255) / 255f, ((c >> 8) & 255) / 255f, ((c >> 16) & 255) / 255f, (c >> 24) / 255f);
                    continue;
                }
                // inv (a, b, c, d, tx, ty) as rows (a, c, tx) and (b, d, ty).
                (pf[p + 8], pf[p + 9], pf[p + 10]) = (f[w + 8], f[w + 10], f[w + 12]);
                (pf[p + 12], pf[p + 13], pf[p + 14]) = (f[w + 9], f[w + 11], f[w + 13]);
                if (kind == 3)
                {
                    int image = (int)u[w + 6];
                    if (image < images)
                    {
                        (pf[p + 20], pf[p + 21]) = (sizes[image].w, sizes[image].h);
                    }
                    if (u[w + 26] != 0)
                    {
                        (pf[p + 24], pf[p + 25], pf[p + 26]) = (f[w + 20], f[w + 21], f[w + 22]);
                        (pf[p + 28], pf[p + 29], pf[p + 30]) = (f[w + 23], f[w + 24], f[w + 25]);
                    }
                    continue;
                }
                (pf[p + 16], pf[p + 17], pf[p + 18], pf[p + 19]) = (f[w + 14], f[w + 15], f[w + 16], f[w + 17]);
                pf[p + 22] = f[w + 18];
                pf[p + 32] = ramp++;
            }
            _paints.SetData(_paintBytes);

            RenderTexture into = direct ? target : Sized(ref _frame, target, GraphicsFormat.R8G8B8A8_UNorm);
            RenderTexture under = Sized(ref _under, into, into.graphicsFormat);
            CommandBuffer cmd = _commands;
            cmd.Clear();
            cmd.SetRenderTarget(into);
            cmd.ClearRenderTarget(false, true, background);
            _properties.Clear();
            _properties.SetTexture(AlphaId, _alpha);
            _properties.SetTexture(RampId, _ramps);
            _properties.SetTexture(RunsId, _runs);
            _properties.SetTexture(UnderId, under);
            _properties.SetTexture(ImageId, Texture2D.blackTexture);
            for (int k = 0; k < fills; k++)
            {
                int w = 7 + k * 28;
                int first = (int)u[w + 1], end = (int)u[w + 2], blend = (int)u[w + 3];
                if (end <= first)
                {
                    continue;
                }
                if (u[w] == 3)
                {
                    // (An image of no pixels paints nothing, as on the CPU; a shader paint is its texture.)
                    int image = (int)u[w + 6];
                    if (image >= images || sizes[image].w * sizes[image].h == 0)
                    {
                        continue;
                    }
                    _properties.SetTexture(ImageId, sizes[image].shader != 0 ? shaders[sizes[image].shader - 1] : _images[image]);
                }
                _properties.SetConstantBuffer(PaintId, _paints, k * stride, PaintBytes);
                // A blend mode reads what is there: a copy of it (the GPU's own blending is over alone).
                // ponytail: the whole frame copied for each blended fill; its rows alone if a
                // file with many shows in a profile.
                if (blend != 0)
                {
                    cmd.CopyTexture(into, under);
                }
                // (The block's values are copied as the draw is recorded.)
                cmd.DrawProcedural(Matrix4x4.identity, _material, blend == 0 ? 0 : 1, MeshTopology.Triangles, 6, end - first, _properties);
            }
            if (!direct)
            {
                _properties.Clear();
                _properties.SetTexture(FrameId, into);
                _properties.SetFloat(StraightId, straight ? 1f : 0f);
                _properties.SetFloat(DecodeId, decode ? 1f : 0f);
                cmd.SetRenderTarget(target);
                cmd.DrawProcedural(Matrix4x4.identity, _present, 0, MeshTopology.Triangles, 3, 1, _properties);
            }
            Graphics.ExecuteCommandBuffer(cmd);
            return true;
        }

        /// <summary>
        /// <paramref name="held"/>, made again where it is not of <paramref name="like"/>'s size or of
        /// <paramref name="format"/>: the frame drawn into before it is put on the target, and the
        /// copy of what a blended fill is over.
        /// </summary>
        static RenderTexture Sized(ref RenderTexture held, RenderTexture like, GraphicsFormat format)
        {
            if (held == null || held.width != like.width || held.height != like.height || held.graphicsFormat != format)
            {
                if (held != null)
                {
                    held.Release();
                    UnityEngine.Object.DestroyImmediate(held);
                }
                held = new RenderTexture(like.width, like.height, 0, format) { hideFlags = HideFlags.HideAndDontSave };
                held.Create();
            }
            return held;
        }

        /// <summary>
        /// Put <paramref name="count"/> bytes of <paramref name="stream"/> from <paramref name="from"/>
        /// in <paramref name="texture"/> (made, or made again at this size and format; the rest left
        /// as it was, never read): read a pixel at a time, as the shader samples it. The same bytes
        /// as it holds are not sent again (an image that stays as it was, frame after frame).
        /// </summary>
        static void Upload(ref Texture2D texture, int width, int height, GraphicsFormat format, ReadOnlySpan<byte> stream, int from, int count)
        {
            bool made = false;
            if (texture == null || texture.width != width || texture.height != height || texture.graphicsFormat != format)
            {
                if (texture != null)
                {
                    UnityEngine.Object.DestroyImmediate(texture);
                }
                made = true;
                texture = new Texture2D(width, height, format, TextureCreationFlags.None)
                {
                    filterMode = FilterMode.Point,
                    wrapMode = TextureWrapMode.Clamp,
                    hideFlags = HideFlags.HideAndDontSave,
                };
            }
            var pixels = texture.GetPixelData<byte>(0);
            int n = Math.Min(count, pixels.Length);
            void* held = Unity.Collections.LowLevel.Unsafe.NativeArrayUnsafeUtility.GetUnsafePtr(pixels);
            fixed (byte* given = stream.Slice(from, n))
            {
                // (One just made is sent whatever it holds: the GPU has none of it yet.)
                if (!made && (n == 0 || Unity.Collections.LowLevel.Unsafe.UnsafeUtility.MemCmp(held, given, n) == 0))
                {
                    return;
                }
                if (n > 0)
                {
                    Unity.Collections.LowLevel.Unsafe.UnsafeUtility.MemCpy(held, given, n);
                }
            }
            texture.Apply(false);
        }

        /// <summary>Let go of what it made on the GPU.</summary>
        public void Dispose()
        {
            _commands.Release();
            _paints?.Release();
            foreach (UnityEngine.Object made in new UnityEngine.Object[] { _alpha, _ramps, _runs, _under, _frame, _material, _present }.Concat(_images))
            {
                if (made != null)
                {
                    UnityEngine.Object.DestroyImmediate(made);
                }
            }
            _images.Clear();
        }
    }
}
