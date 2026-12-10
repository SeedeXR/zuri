#include "ZuriCompositor.h"

#include "CanvasItem.h"
#include "CanvasTypes.h"
#include "CommonRenderResources.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "Engine/Texture2D.h"
#include "Engine/TextureRenderTarget2D.h"
#include "GlobalRenderResources.h"
#include "GlobalShader.h"
#include "PipelineStateCache.h"
#include "PixelShaderUtils.h"
#include "RHICommandList.h"
#include "RHIGlobals.h"
#include "RHIStaticStates.h"
#include "RenderGraphBuilder.h"
#include "RenderGraphUtils.h"
#include "RenderingThread.h"
#include "TextureResource.h"
#include "ZuriShaders.h"

namespace Zuri
{
	namespace
	{
		/** The stream's 32-bit words (raster::Stream::encode in zuri-core). */
		struct FWords
		{
			const uint8* Bytes;
			uint32 U(int32 At) const { uint32 V = 0; FMemory::Memcpy(&V, Bytes + At * 4, 4); return V; }
			float F(int32 At) const { float V = 0; FMemory::Memcpy(&V, Bytes + At * 4, 4); return V; }
		};

		/** A texture of Count bytes of the stream from From (the rest zero), read a pixel at a time by the shader. */
		FRDGTextureRef Upload(FRDGBuilder& GraphBuilder, FRHICommandListImmediate& RHICmdList, const TCHAR* Name, int32 Width, int32 Height, EPixelFormat Format, int32 PixelBytes, const uint8* From, int32 Count)
		{
			TArray<uint8> Data;
			Data.SetNumZeroed(Width * Height * PixelBytes);
			FMemory::Memcpy(Data.GetData(), From, FMath::Clamp(Count, 0, Data.Num()));
			FTextureRHIRef Texture = RHICmdList.CreateTexture(FRHITextureCreateDesc::Create2D(Name, Width, Height, Format).SetFlags(ETextureCreateFlags::ShaderResource).SetInitialState(ERHIAccess::SRVMask));
			RHICmdList.UpdateTexture2D(Texture, 0, FUpdateTextureRegion2D(0, 0, 0, 0, Width, Height), Width * PixelBytes, Data.GetData());
			return GraphBuilder.RegisterExternalTexture(CreateRenderTarget(Texture, Name));
		}

		/**
		 * Whether every part the stream's header says it has is within its bytes (counted in 64
		 * bits), and every texture made of it within Most a side: what Draw then reads unchecked.
		 * Each shader paint drawn on the GPU in it (an image of no pixels), its ShaderPaint and size, in Shaded.
		 */
		bool Readable(const TArray<uint8>& Stream, int64 Most, TArray<FIntVector>& Shaded)
		{
			const int64 Bytes = Stream.Num();
			if (Bytes < 28)
			{
				return false;
			}
			const FWords W{ Stream.GetData() };
			const int64 Fills = W.U(2), Stops = W.U(3), Runs = W.U(4), AlphaBytes = W.U(5), Images = W.U(6);
			if ((7 + Fills * 28) * 4 > Bytes)
			{
				return false;
			}
			int64 Gradients = 0;
			for (int64 K = 0; K < Fills; K++)
			{
				const uint32 Kind = W.U(int32(7 + K * 28));
				Gradients += Kind == 1 || Kind == 2 ? 1 : 0;
			}
			int64 At = (7 + Fills * 28 + Stops * 2) * 4 + Gradients * 2048 + Runs * 16 + (AlphaBytes + 3) / 4 * 4;
			if (At > Bytes || (AlphaBytes + 2047) / 2048 > Most || (Runs + 511) / 512 > Most || Gradients > Most)
			{
				return false;
			}
			for (int64 K = 0; K < Images; K++)
			{
				if (At + 12 > Bytes)
				{
					return false;
				}
				const int64 Width = W.U(int32(At / 4)), Height = W.U(int32(At / 4 + 1));
				const uint32 Shader = W.U(int32(At / 4 + 2));
				const bool bShader = Shader != 0;
				if (Width > Most || Height > Most)
				{
					return false;
				}
				if (bShader)
				{
					Shaded.Emplace(int32(Shader - 1), int32(Width), int32(Height));
				}
				At += 12 + (bShader ? 0 : Width * Height * 4);
				if (At > Bytes)
				{
					return false;
				}
			}
			return true;
		}

		void Draw(FRHICommandListImmediate& RHICmdList, const TArray<uint8>& Stream, FTextureRHIRef Output, FLinearColor Background, bool bStraight, bool bDecode, const TMap<uint32, FTextureRenderTargetResource*>& Painted)
		{
			const FWords W{ Stream.GetData() };
			const int32 Width = int32(W.U(0)), Height = int32(W.U(1)), Fills = int32(W.U(2)), Stops = int32(W.U(3)), Runs = int32(W.U(4)), AlphaBytes = int32(W.U(5)), Images = int32(W.U(6));
			int32 Gradients = 0;
			for (int32 K = 0; K < Fills; K++)
			{
				const uint32 Kind = W.U(7 + K * 28);
				Gradients += Kind == 1 || Kind == 2 ? 1 : 0;
			}
			// Where each part begins: the fills, 28 words each; the stops, 2 each; the ramps, 2048
			// bytes a gradient; the runs, 4 words each; the alpha bytes, padded to a word; the
			// images, 3 words each and their pixels.
			const int32 RampsAt = (7 + Fills * 28 + Stops * 2) * 4;
			const int32 RunsAt = RampsAt + Gradients * 2048;
			const int32 AlphaAt = RunsAt + Runs * 16;
			const int32 ImagesAt = AlphaAt + (AlphaBytes + 3) / 4 * 4;

			FRDGBuilder GraphBuilder(RHICmdList);
			// (Whole numbers are read from bytes, RGBA8: the stream's own. Coverage 2048 a row, ramps
			// 512 texels a gradient, runs 512 a row.)
			FRDGTextureRef Alpha = Upload(GraphBuilder, RHICmdList, TEXT("ZuriAlpha"), 2048, FMath::Max(1, (AlphaBytes + 2047) / 2048), PF_G8, 1, Stream.GetData() + AlphaAt, AlphaBytes);
			FRDGTextureRef Ramps = Upload(GraphBuilder, RHICmdList, TEXT("ZuriRamps"), 512, FMath::Max(1, Gradients), PF_R8G8B8A8, 4, Stream.GetData() + RampsAt, Gradients * 2048);
			FRDGTextureRef RunsTexture = Upload(GraphBuilder, RHICmdList, TEXT("ZuriRuns"), 2048, FMath::Max(1, (Runs + 511) / 512), PF_R8G8B8A8, 4, Stream.GetData() + RunsAt, Runs * 16);
			struct FImage
			{
				FRDGTextureRef Texture = nullptr;
				int32 Width = 0, Height = 0;
			};
			TArray<FImage> ImageList;
			for (int32 At = ImagesAt, K = 0; K < Images; K++)
			{
				FImage Image{ nullptr, int32(W.U(At / 4)), int32(W.U(At / 4 + 1)) };
				// (A shader paint drawn on the GPU has no pixels: its texture, premultiplied.)
				const uint32 Shader = W.U(At / 4 + 2);
				const int32 Size = Shader != 0 ? 0 : Image.Width * Image.Height * 4;
				if (Size > 0)
				{
					Image.Texture = Upload(GraphBuilder, RHICmdList, TEXT("ZuriImage"), Image.Width, Image.Height, PF_R8G8B8A8, 4, Stream.GetData() + At + 12, Size);
				}
				else if (FTextureRenderTargetResource* const* Paint = Shader != 0 ? Painted.Find(Shader - 1) : nullptr)
				{
					if (FTextureRHIRef Texture = (*Paint)->GetRenderTargetTexture())
					{
						Image.Texture = GraphBuilder.RegisterExternalTexture(CreateRenderTarget(Texture, TEXT("ZuriShaderPaint")));
					}
				}
				ImageList.Add(Image);
				At += 12 + Size;
			}

			// (Drawn as the bytes are: into the target, or, for straight alpha or a target that encodes
			// what is written (sRGB), into a frame of its own put on the target after.)
			FRDGTextureRef Shown = GraphBuilder.RegisterExternalTexture(CreateRenderTarget(Output, TEXT("ZuriTarget")));
			const bool bDirect = !bStraight && !bDecode;
			const ETextureCreateFlags Made = TexCreate_ShaderResource | TexCreate_RenderTargetable;
			FRDGTextureRef Target = bDirect ? Shown : GraphBuilder.CreateTexture(FRDGTextureDesc::Create2D(FIntPoint(Width, Height), PF_R8G8B8A8, FClearValueBinding::Transparent, Made), TEXT("ZuriFrame"));
			FRDGTextureRef Under = GraphBuilder.CreateTexture(FRDGTextureDesc::Create2D(FIntPoint(Width, Height), Target->Desc.Format, FClearValueBinding::Transparent, Made), TEXT("ZuriUnder"));
			AddClearRenderTargetPass(GraphBuilder, Target, Background);
			// (Under is read by a blended fill: cleared so that it is never read unwritten.)
			AddClearRenderTargetPass(GraphBuilder, Under, FLinearColor::Transparent);

			TShaderMapRef<FZuriCompositorVS> VertexShader(GetGlobalShaderMap(GMaxRHIFeatureLevel));
			TShaderMapRef<FZuriCompositorPS> PixelShader(GetGlobalShaderMap(GMaxRHIFeatureLevel));
			int32 Ramp = 0;
			for (int32 K = 0; K < Fills; K++)
			{
				const int32 At = 7 + K * 28;
				const uint32 Kind = W.U(At), First = W.U(At + 1), End = W.U(At + 2), Blend = W.U(At + 3);
				// (Its values in the shader's Paint order, the whole numbers as float values.)
				float P[36] = {};
				// (The frame's size; its first row its top, as every Unreal RHI's target has it.)
				P[0] = float(Width);
				P[1] = float(Height);
				P[2] = 1.f;
				P[3] = float(Kind);
				P[23] = FMath::Clamp(W.F(At + 4), 0.f, 1.f);
				P[33] = float(Blend);
				P[34] = float(First);
				P[35] = 1.f;
				FRDGTextureRef Picture = nullptr;
				if (Kind == 0)
				{
					const uint32 C = W.U(At + 7);
					for (int32 I = 0; I < 4; I++)
					{
						P[4 + I] = float((C >> (I * 8)) & 255) / 255.f;
					}
				}
				else
				{
					// (inv, a b c d tx ty, as rows (a, c, tx) and (b, d, ty).)
					for (int32 I = 0; I < 3; I++)
					{
						P[8 + I] = W.F(At + 8 + I * 2);
						P[12 + I] = W.F(At + 9 + I * 2);
					}
					if (Kind == 3)
					{
						const int32 Index = int32(W.U(At + 6));
						if (!ImageList.IsValidIndex(Index))
						{
							continue;
						}
						Picture = ImageList[Index].Texture;
						P[20] = float(ImageList[Index].Width);
						P[21] = float(ImageList[Index].Height);
						if (W.U(At + 26) != 0)
						{
							for (int32 I = 0; I < 3; I++)
							{
								P[24 + I] = W.F(At + 20 + I);
								P[28 + I] = W.F(At + 23 + I);
							}
						}
					}
					else
					{
						for (int32 I = 0; I < 4; I++)
						{
							P[16 + I] = W.F(At + 14 + I);
						}
						P[22] = W.F(At + 18);
						P[32] = float(Ramp++);
					}
				}
				// (No runs, or an image of no pixels: nothing, as on the CPU.)
				if (End <= First || (Kind == 3 && !Picture))
				{
					continue;
				}
				FZuriCompositorParameters* Parameters = GraphBuilder.AllocParameters<FZuriCompositorParameters>();
				FMemory::Memcpy(&Parameters->paint[0], P, sizeof(P));
				Parameters->alpha = Alpha;
				Parameters->ramp = Ramps;
				Parameters->image = Picture ? Picture : Alpha;
				Parameters->under = Under;
				Parameters->runs = RunsTexture;
				Parameters->RenderTargets[0] = FRenderTargetBinding(Target, ERenderTargetLoadAction::ELoad);
				// A blend mode reads what is there: a copy of it (the GPU's own blending is over alone).
				// ponytail: the whole frame copied for each blended fill; its rows alone if a file
				// with many shows in a profile.
				if (Blend != 0)
				{
					AddCopyTexturePass(GraphBuilder, Target, Under);
				}
				const uint32 Instances = End - First;
				const FIntPoint Size(Width, Height);
				GraphBuilder.AddPass(RDG_EVENT_NAME("ZuriFill"), Parameters, ERDGPassFlags::Raster,
					[Parameters, VertexShader, PixelShader, Size, Instances, Blend](FRDGAsyncTask, FRHICommandList& RHICmdList)
					{
						FGraphicsPipelineStateInitializer Init;
						RHICmdList.ApplyCachedRenderTargets(Init);
						RHICmdList.SetViewport(0.f, 0.f, 0.f, float(Size.X), float(Size.Y), 1.f);
						Init.BlendState = Blend != 0 ? TStaticBlendState<>::GetRHI() : TStaticBlendState<CW_RGBA, BO_Add, BF_One, BF_InverseSourceAlpha, BO_Add, BF_One, BF_InverseSourceAlpha>::GetRHI();
						Init.RasterizerState = TStaticRasterizerState<>::GetRHI();
						Init.DepthStencilState = TStaticDepthStencilState<false, CF_Always>::GetRHI();
						Init.PrimitiveType = PT_TriangleList;
						Init.BoundShaderState.VertexDeclarationRHI = GEmptyVertexDeclaration.VertexDeclarationRHI;
						Init.BoundShaderState.VertexShaderRHI = VertexShader.GetVertexShader();
						Init.BoundShaderState.PixelShaderRHI = PixelShader.GetPixelShader();
						SetGraphicsPipelineState(RHICmdList, Init, 0);
						SetShaderParameters(RHICmdList, VertexShader, VertexShader.GetVertexShader(), *Parameters);
						SetShaderParameters(RHICmdList, PixelShader, PixelShader.GetPixelShader(), *Parameters);
						RHICmdList.DrawPrimitive(0, 2, Instances);
					});
			}
			if (!bDirect)
			{
				FZuriPresentParameters* Present = GraphBuilder.AllocParameters<FZuriPresentParameters>();
				Present->Frame = Target;
				Present->Straight = bStraight ? 1.f : 0.f;
				Present->Decode = bDecode ? 1.f : 0.f;
				Present->RenderTargets[0] = FRenderTargetBinding(Shown, ERenderTargetLoadAction::ENoAction);
				TShaderMapRef<FZuriPresentPS> PresentPS(GetGlobalShaderMap(GMaxRHIFeatureLevel));
				FPixelShaderUtils::AddFullscreenPass(GraphBuilder, GetGlobalShaderMap(GMaxRHIFeatureLevel), RDG_EVENT_NAME("ZuriPresent"), PresentPS, Present, FIntRect(0, 0, Width, Height));
			}
			GraphBuilder.Execute();
		}
	}

	bool DrawStream(TArray<uint8> Stream, UTextureRenderTarget2D* Target, FLinearColor Background, bool bStraight, const TMap<uint32, TObjectPtr<UTextureRenderTarget2D>>& Shaders)
	{
		// (Where it cannot draw it as the runtime would, nothing: a GPU without the shaders (below
		// SM5), a target not of 8 bits a channel, of one sample and made, or a stream of another
		// size, not whole, or past what the GPU holds, or a shader paint drawn on the GPU without
		// its texture of its size.)
		TArray<FIntVector> Shaded;
		if (!Target || !IsFeatureLevelSupported(GMaxRHIShaderPlatform, ERHIFeatureLevel::SM5) || !Readable(Stream, GMaxTextureDimensions, Shaded))
		{
			return false;
		}
		TMap<uint32, FTextureRenderTargetResource*> Painted;
		for (const FIntVector& Paint : Shaded)
		{
			const TObjectPtr<UTextureRenderTarget2D>* Texture = Shaders.Find(uint32(Paint.X));
			FTextureRenderTargetResource* Resource = Texture && *Texture && (*Texture)->SizeX == Paint.Y && (*Texture)->SizeY == Paint.Z ? (*Texture)->GameThread_GetRenderTargetResource() : nullptr;
			if (!Resource)
			{
				return false;
			}
			Painted.Add(uint32(Paint.X), Resource);
		}
		const EPixelFormat Format = Target->GetFormat();
		if ((Format != PF_R8G8B8A8 && Format != PF_B8G8R8A8) || Target->GetSampleCount() != ETextureRenderTargetSampleCount::RTSC_1)
		{
			return false;
		}
		const FWords W{ Stream.GetData() };
		if (int32(W.U(0)) != Target->SizeX || int32(W.U(1)) != Target->SizeY)
		{
			return false;
		}
		FTextureRenderTargetResource* Resource = Target->GameThread_GetRenderTargetResource();
		if (!Resource)
		{
			return false;
		}
		ENQUEUE_RENDER_COMMAND(ZuriDrawStream)([Stream = MoveTemp(Stream), Resource, Background, bStraight, Painted = MoveTemp(Painted)](FRHICommandListImmediate& RHICmdList)
		{
			if (FTextureRHIRef Output = Resource->GetRenderTargetTexture())
			{
				// (Whether it encodes what is written: the resource's own say.)
				const bool bDecode = EnumHasAnyFlags(Output->GetFlags(), TexCreate_SRGB);
				Draw(RHICmdList, Stream, Output, Background, bStraight, bDecode, Painted);
			}
		});
		return true;
	}

	void DrawModel(TArray<float> Corners, UTexture2D* Picture, UTextureRenderTarget2D* Out)
	{
		FTextureRenderTargetResource* OutResource = Out->GameThread_GetRenderTargetResource();
		FTextureResource* PictureResource = Picture ? Picture->GetResource() : nullptr;
		const FIntPoint Size(Out->SizeX, Out->SizeY);
		ENQUEUE_RENDER_COMMAND(ZuriModel)([Corners = MoveTemp(Corners), PictureResource, OutResource, Size](FRHICommandListImmediate& RHICmdList)
		{
			FRDGBuilder GraphBuilder(RHICmdList);
			FZuriModelParameters* Parameters = GraphBuilder.AllocParameters<FZuriModelParameters>();
			// (Its corners, three RGBA32F texels each, 1024 a row; its picture, or white where none.)
			const int32 Texels = Corners.Num() / 4;
			Parameters->corners = Upload(GraphBuilder, RHICmdList, TEXT("ZuriCorners"), 1024, FMath::Max(1, (Texels + 1023) / 1024), PF_A32B32G32R32F, 16, reinterpret_cast<const uint8*>(Corners.GetData()), Corners.Num() * 4);
			const FTextureRHIRef Painted = PictureResource ? PictureResource->TextureRHI : nullptr;
			Parameters->picture = GraphBuilder.RegisterExternalTexture(CreateRenderTarget(Painted ? Painted : GWhiteTexture->TextureRHI, TEXT("ZuriPicture")));
			// (Its size, painted or not, and y up in clip space toward the first row: every Unreal RHI's.)
			Parameters->model[0] = FVector4f(float(Size.X), float(Size.Y), Painted ? 1.f : 0.f, 1.f);
			// (A depth buffer of its own, cleared to the far 1: the nearer kept, the first of a tie, as the CPU.)
			FRDGTextureRef Depth = GraphBuilder.CreateTexture(FRDGTextureDesc::Create2D(Size, PF_DepthStencil, FClearValueBinding(1.f), TexCreate_DepthStencilTargetable), TEXT("ZuriModelDepth"));
			FRDGTextureRef Target = GraphBuilder.RegisterExternalTexture(CreateRenderTarget(OutResource->GetRenderTargetTexture(), TEXT("ZuriModel")));
			AddClearRenderTargetPass(GraphBuilder, Target, FLinearColor::Transparent);
			Parameters->RenderTargets[0] = FRenderTargetBinding(Target, ERenderTargetLoadAction::ELoad);
			Parameters->RenderTargets.DepthStencil = FDepthStencilBinding(Depth, ERenderTargetLoadAction::EClear, ERenderTargetLoadAction::ENoAction, FExclusiveDepthStencil::DepthWrite_StencilNop);
			TShaderMapRef<FZuriModelVS> VertexShader(GetGlobalShaderMap(GMaxRHIFeatureLevel));
			TShaderMapRef<FZuriModelPS> PixelShader(GetGlobalShaderMap(GMaxRHIFeatureLevel));
			const uint32 Triangles = uint32(Corners.Num() / 36);
			GraphBuilder.AddPass(RDG_EVENT_NAME("ZuriModel"), Parameters, ERDGPassFlags::Raster,
				[Parameters, VertexShader, PixelShader, Size, Triangles](FRDGAsyncTask, FRHICommandList& RHICmdList)
				{
					FGraphicsPipelineStateInitializer Init;
					RHICmdList.ApplyCachedRenderTargets(Init);
					RHICmdList.SetViewport(0.f, 0.f, 0.f, float(Size.X), float(Size.Y), 1.f);
					Init.BlendState = TStaticBlendState<>::GetRHI();
					Init.RasterizerState = TStaticRasterizerState<FM_Solid, CM_None>::GetRHI();
					Init.DepthStencilState = TStaticDepthStencilState<true, CF_Less>::GetRHI();
					Init.PrimitiveType = PT_TriangleList;
					Init.BoundShaderState.VertexDeclarationRHI = GEmptyVertexDeclaration.VertexDeclarationRHI;
					Init.BoundShaderState.VertexShaderRHI = VertexShader.GetVertexShader();
					Init.BoundShaderState.PixelShaderRHI = PixelShader.GetPixelShader();
					SetGraphicsPipelineState(RHICmdList, Init, 0);
					SetShaderParameters(RHICmdList, VertexShader, VertexShader.GetVertexShader(), *Parameters);
					SetShaderParameters(RHICmdList, PixelShader, PixelShader.GetPixelShader(), *Parameters);
					RHICmdList.DrawPrimitive(0, Triangles, 1);
				});
			GraphBuilder.Execute();
		});
	}

	void DrawShaderPaint(UMaterialInstanceDynamic* Material, UTextureRenderTarget2D* Color, UTextureRenderTarget2D* Alpha, UTextureRenderTarget2D* Out, bool bPremultiply)
	{
		// (Its shaders made now where the editor is still making them: never the engine's stand-in.)
		Material->EnsureIsComplete();
		// Its color, then its alpha as gray: the same material, its ZuriAlpha 0 then 1. Over the whole
		// target, its UV (0, 0) the top left: the paint's uv at each pixel's centre, as the web's.
		for (UTextureRenderTarget2D* Into : { Color, Alpha })
		{
			Material->SetScalarParameterValue(TEXT("ZuriAlpha"), Into == Alpha ? 1.f : 0.f);
			FCanvas Canvas(Into->GameThread_GetRenderTargetResource(), nullptr, FGameTime::GetTimeSinceAppStart(), GMaxRHIFeatureLevel);
			FCanvasTileItem Tile(FVector2D::ZeroVector, Material->GetRenderProxy(), FVector2D(Into->SizeX, Into->SizeY));
			Canvas.DrawItem(Tile);
			Canvas.Flush_GameThread();
		}
		FTextureRenderTargetResource* ColorResource = Color->GameThread_GetRenderTargetResource();
		FTextureRenderTargetResource* AlphaResource = Alpha->GameThread_GetRenderTargetResource();
		FTextureRenderTargetResource* OutResource = Out->GameThread_GetRenderTargetResource();
		const FIntPoint Size(Out->SizeX, Out->SizeY);
		ENQUEUE_RENDER_COMMAND(ZuriPaint)([ColorResource, AlphaResource, OutResource, Size, bPremultiply](FRHICommandListImmediate& RHICmdList)
		{
			FRDGBuilder GraphBuilder(RHICmdList);
			FZuriPaintParameters* Parameters = GraphBuilder.AllocParameters<FZuriPaintParameters>();
			Parameters->Color = GraphBuilder.RegisterExternalTexture(CreateRenderTarget(ColorResource->GetRenderTargetTexture(), TEXT("ZuriPaintColor")));
			Parameters->Alpha = GraphBuilder.RegisterExternalTexture(CreateRenderTarget(AlphaResource->GetRenderTargetTexture(), TEXT("ZuriPaintAlpha")));
			Parameters->Premultiply = bPremultiply ? 1.f : 0.f;
			Parameters->RenderTargets[0] = FRenderTargetBinding(GraphBuilder.RegisterExternalTexture(CreateRenderTarget(OutResource->GetRenderTargetTexture(), TEXT("ZuriPaint"))), ERenderTargetLoadAction::ENoAction);
			TShaderMapRef<FZuriPaintPS> PixelShader(GetGlobalShaderMap(GMaxRHIFeatureLevel));
			FPixelShaderUtils::AddFullscreenPass(GraphBuilder, GetGlobalShaderMap(GMaxRHIFeatureLevel), RDG_EVENT_NAME("ZuriPaint"), PixelShader, Parameters, FIntRect(0, 0, Size.X, Size.Y));
			GraphBuilder.Execute();
		});
	}
}
