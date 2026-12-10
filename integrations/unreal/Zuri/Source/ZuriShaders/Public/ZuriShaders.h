#pragma once

#include "CoreMinimal.h"
#include "GlobalShader.h"
#include "RenderGraphResources.h"
#include "ShaderParameterStruct.h"

/**
 * What the compositor's shader takes (Shaders/Private/ZuriCompositor.usf, naga's HLSL of the
 * runtime's compositor.wgsl): a fill's values as nine vec4s in its Paint's order, and the textures
 * of the frame's bytes. Both stages take the same.
 */
BEGIN_SHADER_PARAMETER_STRUCT(FZuriCompositorParameters, ZURISHADERS_API)
	SHADER_PARAMETER_ARRAY(FVector4f, paint, [9])
	SHADER_PARAMETER_RDG_TEXTURE(Texture2D, alpha)
	SHADER_PARAMETER_RDG_TEXTURE(Texture2D, ramp)
	SHADER_PARAMETER_RDG_TEXTURE(Texture2D, image)
	SHADER_PARAMETER_RDG_TEXTURE(Texture2D, under)
	SHADER_PARAMETER_RDG_TEXTURE(Texture2D, runs)
	RENDER_TARGET_BINDING_SLOTS()
END_SHADER_PARAMETER_STRUCT()

/** Two triangles a run, an instance a run, read from `runs`: no vertex buffer. */
class FZuriCompositorVS : public FGlobalShader
{
public:
	DECLARE_EXPORTED_GLOBAL_SHADER(FZuriCompositorVS, ZURISHADERS_API);
	using FParameters = FZuriCompositorParameters;
	SHADER_USE_PARAMETER_STRUCT(FZuriCompositorVS, FGlobalShader);

	static bool ShouldCompilePermutation(const FGlobalShaderPermutationParameters& Parameters)
	{
		return IsFeatureLevelSupported(Parameters.Platform, ERHIFeatureLevel::SM5);
	}
};

/** A fill's paint, covered and laid over what is there (by a blend mode, from `under`). */
class FZuriCompositorPS : public FGlobalShader
{
public:
	DECLARE_EXPORTED_GLOBAL_SHADER(FZuriCompositorPS, ZURISHADERS_API);
	using FParameters = FZuriCompositorParameters;
	SHADER_USE_PARAMETER_STRUCT(FZuriCompositorPS, FGlobalShader);

	static bool ShouldCompilePermutation(const FGlobalShaderPermutationParameters& Parameters)
	{
		return IsFeatureLevelSupported(Parameters.Platform, ERHIFeatureLevel::SM5);
	}
};

/** What the paint shader takes (Shaders/Private/ZuriPaint.usf): a shader paint's color and alpha, drawn apart. */
BEGIN_SHADER_PARAMETER_STRUCT(FZuriPaintParameters, ZURISHADERS_API)
	SHADER_PARAMETER_RDG_TEXTURE(Texture2D, Color)
	SHADER_PARAMETER_RDG_TEXTURE(Texture2D, Alpha)
	SHADER_PARAMETER(float, Premultiply)
	RENDER_TARGET_BINDING_SLOTS()
END_SHADER_PARAMETER_STRUCT()

/** A shader paint's color and alpha put together: straight, or premultiplied. */
class FZuriPaintPS : public FGlobalShader
{
public:
	DECLARE_EXPORTED_GLOBAL_SHADER(FZuriPaintPS, ZURISHADERS_API);
	using FParameters = FZuriPaintParameters;
	SHADER_USE_PARAMETER_STRUCT(FZuriPaintPS, FGlobalShader);

	static bool ShouldCompilePermutation(const FGlobalShaderPermutationParameters& Parameters)
	{
		return IsFeatureLevelSupported(Parameters.Platform, ERHIFeatureLevel::SM5);
	}
};

/**
 * What the model shader takes (Shaders/Private/ZuriModel.usf, naga's HLSL of the runtime's
 * model.wgsl): its texture's size, whether it is painted, and which way y runs; its corners, three
 * RGBA32F texels each, 1024 a row; its picture. Both stages take the same.
 */
BEGIN_SHADER_PARAMETER_STRUCT(FZuriModelParameters, ZURISHADERS_API)
	SHADER_PARAMETER_ARRAY(FVector4f, model, [1])
	SHADER_PARAMETER_RDG_TEXTURE(Texture2D, corners)
	SHADER_PARAMETER_RDG_TEXTURE(Texture2D, picture)
	RENDER_TARGET_BINDING_SLOTS()
END_SHADER_PARAMETER_STRUCT()

/** A corner a vertex, read from `corners`: no vertex buffer. */
class FZuriModelVS : public FGlobalShader
{
public:
	DECLARE_EXPORTED_GLOBAL_SHADER(FZuriModelVS, ZURISHADERS_API);
	using FParameters = FZuriModelParameters;
	SHADER_USE_PARAMETER_STRUCT(FZuriModelVS, FGlobalShader);

	static bool ShouldCompilePermutation(const FGlobalShaderPermutationParameters& Parameters)
	{
		return IsFeatureLevelSupported(Parameters.Platform, ERHIFeatureLevel::SM5);
	}
};

/** A model's lit color times its picture, premultiplied. */
class FZuriModelPS : public FGlobalShader
{
public:
	DECLARE_EXPORTED_GLOBAL_SHADER(FZuriModelPS, ZURISHADERS_API);
	using FParameters = FZuriModelParameters;
	SHADER_USE_PARAMETER_STRUCT(FZuriModelPS, FGlobalShader);

	static bool ShouldCompilePermutation(const FGlobalShaderPermutationParameters& Parameters)
	{
		return IsFeatureLevelSupported(Parameters.Platform, ERHIFeatureLevel::SM5);
	}
};

/** What the present shader takes (Shaders/Private/ZuriPresent.usf): the frame drawn, and how to put it on the target. */
BEGIN_SHADER_PARAMETER_STRUCT(FZuriPresentParameters, ZURISHADERS_API)
	SHADER_PARAMETER_RDG_TEXTURE(Texture2D, Frame)
	SHADER_PARAMETER(float, Straight)
	SHADER_PARAMETER(float, Decode)
	RENDER_TARGET_BINDING_SLOTS()
END_SHADER_PARAMETER_STRUCT()

/** The frame's bytes put on the target: straight alpha where asked, decoded for an sRGB target. */
class FZuriPresentPS : public FGlobalShader
{
public:
	DECLARE_EXPORTED_GLOBAL_SHADER(FZuriPresentPS, ZURISHADERS_API);
	using FParameters = FZuriPresentParameters;
	SHADER_USE_PARAMETER_STRUCT(FZuriPresentPS, FGlobalShader);

	static bool ShouldCompilePermutation(const FGlobalShaderPermutationParameters& Parameters)
	{
		return IsFeatureLevelSupported(Parameters.Platform, ERHIFeatureLevel::SM5);
	}
};
