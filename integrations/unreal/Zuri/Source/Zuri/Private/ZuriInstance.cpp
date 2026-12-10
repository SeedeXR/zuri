#include "ZuriInstance.h"

#include "ZuriCompositor.h"

#include "Components/AudioComponent.h"
#include "Engine/Texture2D.h"
#include "Engine/TextureRenderTarget2D.h"
#include "Engine/World.h"
#include "Kismet/GameplayStatics.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "RHIGlobals.h"
#include "RHITypes.h"
#include "RHIShaderPlatform.h"
#include "Sound/SoundCue.h"
#include "Sound/SoundNodeWavePlayer.h"
#include "Sound/SoundWave.h"
#include "Templates/SharedPointer.h"
#include "TextureResource.h"
#include "UObject/Package.h"
#include "ZuriFile.h"
#include "ZuriRuntime.h"

// The enums are passed to the runtime as they are.
static_assert(static_cast<uint32>(EZuriFit::Contain) == ZURI_FIT_CONTAIN && static_cast<uint32>(EZuriFit::ScaleDown) == ZURI_FIT_SCALE_DOWN, "EZuriFit must match ZURI_FIT_*");
static_assert(static_cast<uint32>(EZuriAlignment::Center) << 8 == ZURI_ALIGN_CENTER && static_cast<uint32>(EZuriAlignment::BottomRight) << 8 == ZURI_ALIGN_BOTTOM_RIGHT, "EZuriAlignment << 8 must match ZURI_ALIGN_*");
static_assert(static_cast<uint32>(EZuriPropertyType::Number) == ZURI_NUMBER && static_cast<uint32>(EZuriPropertyType::Enum) == ZURI_ENUM, "EZuriPropertyType must match the ZURI_* property types");

/** The largest render target side the runtime accepts. */
static constexpr int32 MaxRenderSize = 16384;

void FZuriInstanceDeleter::operator()(ZuriInstance* Handle) const
{
	zuri_instance_free(Handle);
}

UZuriInstance* UZuriInstance::Create(UObject* Outer, UZuriFile* File, const FString& Artboard)
{
	int32 ArtboardIndex = 0;
	if (File && !Artboard.IsEmpty())
	{
		ArtboardIndex = Zuri::FindName(File->ArtboardNames, Artboard);
		if (ArtboardIndex == INDEX_NONE)
		{
			UE_LOG(LogZuri, Error, TEXT("%s has no artboard called '%s'."), *File->GetName(), *Artboard);
			return nullptr;
		}
	}
	return CreateByIndex(Outer, File, ArtboardIndex);
}

UZuriInstance* UZuriInstance::CreateByIndex(UObject* Outer, UZuriFile* File, int32 ArtboardIndex)
{
	// A negative index wraps to one the runtime rejects.
	ZuriInstance* NewHandle = zuri_instance_new(File ? File->GetHandle() : nullptr, static_cast<uint32>(ArtboardIndex));
	if (!NewHandle)
	{
		UE_LOG(LogZuri, Error, TEXT("Cannot create an instance of %s: %s"), *GetNameSafe(File), *Zuri::LastError());
		return nullptr;
	}

	UZuriInstance* Instance = NewObject<UZuriInstance>(Outer ? Outer : GetTransientPackage());
	Instance->Handle.Reset(NewHandle);
	Instance->File = File;
	Instance->Sounds = File->Sounds;
	if (File->Sounds.IsEmpty() && zuri_file_sound_count(File->GetHandle()) > 0)
	{
		UE_LOG(LogZuri, Warning, TEXT("%s has sounds but no Sound Waves, so they will not be played: reimport it. (Sound Waves are made when a .zur is imported.)"), *File->GetName());
	}
	zuri_instance_autoplay(NewHandle);
	return Instance;
}

void UZuriInstance::BeginDestroy()
{
	// (What it plays over and over is stopped by what lets go of it, StopLoops: not here, in the collector's pass.)
	// Here rather than in the destructor, which may run off the game thread.
	Handle.Reset();
	Super::BeginDestroy();
}

void UZuriInstance::Spawn(const UWorld* World, USoundWave* Sound, float Volume, float Pitch, bool bLoop)
{
	// One that plays over and over is played by a cue of one wave player that loops it, as the engine loops a wave
	// (seamlessly, the wave itself left as it is; the component that plays it holds it), kept while it plays, and
	// stopped when told to.
	// ponytail: one the engine stops (its voice limits) is not started again till its event or an unmute; restart it
	// from OnAudioFinishedNative if a scene with many voices needs that.
	USoundBase* Played = Sound;
	if (bLoop)
	{
		USoundCue* Cue = NewObject<USoundCue>(this);
		USoundNodeWavePlayer* Player = NewObject<USoundNodeWavePlayer>(Cue);
		Player->SetSoundWave(Sound);
		Player->bLooping = true;
		Cue->FirstNode = Player;
		// (Under the wave's own rules: its class, its concurrency, its priority, where it is heard and sent.)
		Cue->SoundClassObject = Sound->SoundClassObject;
		Cue->ConcurrencySet = Sound->ConcurrencySet;
		Cue->ConcurrencyOverrides = Sound->ConcurrencyOverrides;
		Cue->bOverrideConcurrency = Sound->bOverrideConcurrency;
		Cue->Priority = Sound->Priority;
		Cue->AttenuationSettings = Sound->AttenuationSettings;
		Cue->SoundSubmixObject = Sound->SoundSubmixObject;
		Cue->bEnableBaseSubmix = Sound->bEnableBaseSubmix;
		// (A new cue is at three quarters of the volume: the wave's own, as it is played once.)
		Cue->VolumeMultiplier = 1.0f;
		Cue->PitchMultiplier = 1.0f;
		Cue->CacheAggregateValues();
		Played = Cue;
	}
	if (UAudioComponent* Component = UGameplayStatics::SpawnSound2D(World, Played, Volume, Pitch, 0.0f, nullptr, false, !bLoop))
	{
		if (bLoop)
		{
			Loops.Add(Component);
		}
		Playing.Emplace(Sound, Component, bLoop);
	}
}

void UZuriInstance::StopSounds(const USoundWave* Sound, bool bLoopsOnly)
{
	for (const auto& [Of, Weak, bLoop] : Playing)
	{
		UAudioComponent* Component = Weak.Get();
		if (IsValid(Component) && (!Sound || Of == Sound) && (!bLoopsOnly || bLoop))
		{
			// (And one kept while it plays over and over is let go of.)
			Component->Stop();
			if (bLoop)
			{
				Loops.Remove(Component);
				Component->DestroyComponent();
			}
		}
	}
}

FVector2D UZuriInstance::GetArtboardSize() const
{
	return FVector2D(zuri_instance_width(Handle.Get()), zuri_instance_height(Handle.Get()));
}

TArray<FString> UZuriInstance::GetStateMachineNames() const
{
	return Zuri::ReadNames(Handle.Get(), zuri_instance_state_machine_count(Handle.Get()), zuri_instance_state_machine_name);
}

TArray<FString> UZuriInstance::GetAnimationNames() const
{
	return Zuri::ReadNames(Handle.Get(), zuri_instance_animation_count(Handle.Get()), zuri_instance_animation_name);
}

bool UZuriInstance::Play(const FString& Name)
{
	if (Name.IsEmpty())
	{
		zuri_instance_autoplay(Handle.Get());
		return true;
	}

	// INDEX_NONE wraps to an index the runtime rejects.
	const bool bPlaying = zuri_instance_play_state_machine(Handle.Get(), static_cast<uint32>(Zuri::FindName(GetStateMachineNames(), Name)))
		|| zuri_instance_play_animation(Handle.Get(), static_cast<uint32>(Zuri::FindName(GetAnimationNames(), Name)));
	if (!bPlaying)
	{
		UE_LOG(LogZuri, Warning, TEXT("%s has no state machine or animation called '%s'."), *GetNameSafe(File), *Name);
	}
	return bPlaying;
}

bool UZuriInstance::Seek(float Seconds)
{
	return zuri_instance_seek(Handle.Get(), Seconds);
}

TArray<int32> UZuriInstance::GetLayerStates() const
{
	TArray<int32> States;
	const uint32 Count = zuri_instance_layer_count(Handle.Get());
	States.Reserve(static_cast<int32>(Count));
	for (uint32 Layer = 0; Layer < Count; ++Layer)
	{
		// ZURI_NONE becomes INDEX_NONE.
		States.Add(static_cast<int32>(zuri_instance_layer_state(Handle.Get(), Layer)));
	}
	return States;
}

TArray<FString> UZuriInstance::GetDeclaredEvents() const
{
	return Zuri::ReadNames(Handle.Get(), zuri_instance_declared_event_count(Handle.Get()), zuri_instance_declared_event_name);
}

bool UZuriInstance::GetObjectProperty(uint32 Object, uint32 Key, float& OutValue) const
{
	return zuri_instance_get_property(Handle.Get(), Object, Key, &OutValue);
}

bool UZuriInstance::GetObjectPropertyColor(uint32 Object, uint32 Key, FColor& OutColor) const
{
	uint32 Argb = 0;
	const bool bFound = zuri_instance_get_property_color(Handle.Get(), Object, Key, &Argb);
	if (bFound)
	{
		OutColor = FColor(Argb);
	}
	return bFound;
}

bool UZuriInstance::DrawShaderPaints(bool bOnGpu)
{
	// (Not below SM5, where the shader that puts a paint together is not made: their color there.)
	ZuriInstance* Instance = IsFeatureLevelSupported(GMaxRHIShaderPlatform, ERHIFeatureLevel::SM5) ? Handle.Get() : nullptr;
	// (Turned to the GPU, a frame recorded before has the paints as the CPU's pixels: recorded again.)
	bool bMade = bOnGpu && !bShaderPaintsOnGpu;
	bShaderPaintsOnGpu = bOnGpu;
	TSet<uint32> Asked;
	for (uint32 Index = 0, Count = Instance ? zuri_instance_shader_request_count(Instance) : 0; Index < Count; ++Index)
	{
		ZuriShaderRequest Request;
		if (!zuri_instance_shader_request(Instance, Index, &Request))
		{
			continue;
		}
		Asked.Add(Request.paint);
		UMaterialInterface* Material = File ? File->ShaderMaterials.FindRef(Request.asset).Get() : nullptr;
		const int32 Width = int32(Request.width), Height = int32(Request.height);
		if (!Material || Width <= 0 || Height <= 0)
		{
			continue;
		}
		TObjectPtr<UMaterialInstanceDynamic>& Drawn = ShaderMaterials.FindOrAdd(Request.asset);
		if (!Drawn)
		{
			Drawn = UMaterialInstanceDynamic::Create(Material, this);
		}
		// (Linear, 8 bits a channel: the shader's values are the bytes, sRGB-encoded as the runtime's colors.)
		const auto Of = [&](TMap<uint32, TObjectPtr<UTextureRenderTarget2D>>& Textures) -> UTextureRenderTarget2D*
		{
			TObjectPtr<UTextureRenderTarget2D>& Made = Textures.FindOrAdd(Request.paint);
			if (!Made || Made->SizeX != Width || Made->SizeY != Height)
			{
				Made = NewObject<UTextureRenderTarget2D>(this);
				Made->ClearColor = FLinearColor::Transparent;
				Made->InitCustomFormat(Width, Height, PF_R8G8B8A8, true);
				Made->UpdateResourceImmediate(true);
				bMade = true;
			}
			return Made;
		};
		UTextureRenderTarget2D* Color = Of(ShaderColors);
		UTextureRenderTarget2D* Alpha = Of(ShaderAlphas);
		UTextureRenderTarget2D* Paint = Of(ShaderPaints);
		Drawn->SetVectorParameterValue(TEXT("ZuriView"), FLinearColor(float(Width), float(Height), Request.time, 0.f));
		Drawn->SetVectorParameterValue(TEXT("ZuriParams"), FLinearColor(Request.params[0], Request.params[1], Request.params[2], Request.params[3]));
		Zuri::DrawShaderPaint(Drawn, Color, Alpha, Paint, bOnGpu);
		if (bOnGpu)
		{
			zuri_instance_set_shader_drawn(Instance, Request.paint, Request.width, Request.height);
			continue;
		}
		// ponytail: read back at once, a stall per paint per frame (as the web's 2D canvas does); a
		// frame later with FRHIGPUTextureReadback if it shows in a profile, or SetDrawOnGpu, which reads nothing back.
		TArray<FColor> Read;
		if (Paint->GameThread_GetRenderTargetResource()->ReadPixels(Read) && Read.Num() == Width * Height)
		{
			// (FColor is BGRA in memory: RGBA once its R and B change places.)
			for (FColor& Pixel : Read)
			{
				Swap(Pixel.R, Pixel.B);
			}
			zuri_instance_set_shader_texture(Instance, Request.paint, Request.width, Request.height, reinterpret_cast<const uint8*>(Read.GetData()));
		}
	}
	// (A paint not asked for, out of sight, lets its textures go.)
	for (auto It = ShaderPaints.CreateIterator(); It; ++It)
	{
		if (!Asked.Contains(It.Key()))
		{
			ShaderColors.Remove(It.Key());
			ShaderAlphas.Remove(It.Key());
			It.RemoveCurrent();
		}
	}
	return bMade;
}

void UZuriInstance::DrawModels()
{
	ZuriInstance* Instance = Handle.Get();
	// (A texture not asked for lets go: those asked for kept.)
	TMap<uint32, TObjectPtr<UTextureRenderTarget2D>> Kept;
	for (uint32 Index = 0, Count = Instance ? zuri_instance_model_request_count(Instance) : 0; Index < Count; ++Index)
	{
		ZuriModelRequest Request;
		const float* Corners = zuri_instance_model_request(Instance, Index, &Request) ? zuri_instance_model_corners(Instance, Index) : nullptr;
		if (!Corners)
		{
			continue;
		}
		const int32 Width = int32(Request.width), Height = int32(Request.height);
		TObjectPtr<UTextureRenderTarget2D>& Made = Kept.Add(Request.key, ModelTextures.FindRef(Request.key));
		if (!Made || Made->SizeX != Width || Made->SizeY != Height)
		{
			// (Linear, 8 bits a channel: the bytes as written, as the CPU's.)
			Made = NewObject<UTextureRenderTarget2D>(this);
			Made->ClearColor = FLinearColor::Transparent;
			Made->InitCustomFormat(Width, Height, PF_R8G8B8A8, true);
			Made->UpdateResourceImmediate(true);
		}
		// (Its picture uploaded once, or none: not decoded yet, its lit colors.)
		// ponytail: an image set again after is not seen: upload by what changed if a scene swaps a model's picture.
		UTexture2D* Picture = nullptr;
		if (Request.texture != ZURI_NONE)
		{
			TObjectPtr<UTexture2D>& Had = ModelPictures.FindOrAdd(Request.texture);
			uint32 PictureWidth = 0, PictureHeight = 0;
			const uint8* Decoded = Had ? nullptr : zuri_file_image_pixels(File->GetHandle(), Request.texture, &PictureWidth, &PictureHeight);
			if (Decoded)
			{
				Had = UTexture2D::CreateTransient(int32(PictureWidth), int32(PictureHeight), PF_R8G8B8A8);
				Had->SRGB = false;
				Had->NeverStream = true;
				FByteBulkData& Mip = Had->GetPlatformData()->Mips[0].BulkData;
				FMemory::Memcpy(Mip.Lock(LOCK_READ_WRITE), Decoded, PictureWidth * PictureHeight * 4);
				Mip.Unlock();
				Had->UpdateResource();
			}
			Picture = Had;
		}
		Zuri::DrawModel(TArray<float>(Corners, int32(Request.corners * 12)), Picture, Made);
	}
	ModelTextures = MoveTemp(Kept);
}

bool UZuriInstance::Advance(float DeltaSeconds)
{
	const bool bChanged = zuri_instance_advance(Handle.Get(), DeltaSeconds);
	bDirty |= bChanged;

	// What the scripts said goes to the log.
	const uint32 Said = zuri_instance_poll_script_messages(Handle.Get());
	for (const FString& Message : Zuri::ReadNames(Handle.Get(), Said, zuri_instance_script_message))
	{
		UE_LOG(LogZuri, Warning, TEXT("%s: %s"), *GetNameSafe(File), *Message);
	}

	// Read every name and sound before broadcasting: a handler may call back into this instance.
	const uint32 EventCount = zuri_instance_poll_events(Handle.Get());
	const TArray<FString> Events = Zuri::ReadNames(Handle.Get(), EventCount, zuri_instance_event_name);
	const TArray<FString> Sources = Zuri::ReadNames(Handle.Get(), EventCount, zuri_instance_event_from);
	struct FPlayed
	{
		USoundWave* Sound;
		float Volume;
		float Pitch;
		bool bLoop;
		bool bStops;
	};
	TArray<FPlayed, TInlineAllocator<4>> Played;
	TArray<TPair<FName, FString>, TInlineAllocator<2>> Asked;
	for (uint32 Index = 0; Index < EventCount; ++Index)
	{
		float Volume = 1.0f, Pitch = 1.0f;
		// No sound has the id an event without one reports, and a file that was not imported has no sounds at all.
		if (USoundWave* Sound = Sounds.FindRef(zuri_instance_event_sound(Handle.Get(), Index, &Volume)))
		{
			const uint8 How = zuri_instance_event_sound_how(Handle.Get(), Index, &Pitch);
			Played.Add({ Sound, Volume, Pitch, (How & 1) != 0, (How & 2) != 0 });
		}
		const FString Url = Zuri::ReadString([&](char* Buffer, size_t Capacity) { return zuri_instance_event_url(Handle.Get(), Index, Buffer, Capacity, nullptr); });
		if (!Url.IsEmpty())
		{
			Asked.Emplace(FName(*Events[Index]), Url);
		}
	}

	// Sounds first, so that a handler which ends the instance does not cut off the sound of its own event.
	const UWorld* World = GetWorld();
	// (Muted, what plays over and over stops; unmuted, what the scene plays over and over plays again. What plays
	// once ends by itself.)
	const bool bSounds = !bMuted && World && World->IsGameWorld();
	if (bMuted && !bSilenced)
	{
		HushLoops();
	}
	else if (bSounds && bSilenced)
	{
		for (const auto& [Of, How] : Wanted)
		{
			Spawn(World, Of, How.Key, How.Value, true);
		}
		bSilenced = false;
	}
	for (const FPlayed& Sound : Played)
	{
		OnZuriSoundHow.Broadcast(Sound.Sound, Sound.Volume, Sound.Pitch, Sound.bLoop, Sound.bStops);
		// An event that stops its sound plays none; what the scene plays over and over is kept, to play again unmuted.
		if (Sound.bStops)
		{
			Wanted.Remove(Sound.Sound);
			StopSounds(Sound.Sound, false);
			continue;
		}
		if (Sound.bLoop)
		{
			Wanted.Add(Sound.Sound, { Sound.Volume, Sound.Pitch });
		}
		if (bSounds)
		{
			Spawn(World, Sound.Sound, Sound.Volume, Sound.Pitch, Sound.bLoop);
		}
		OnZuriSound.Broadcast(Sound.Sound, Sound.Volume);
	}
	Playing.RemoveAll([](const auto& Of) { return !Of.template Get<1>().IsValid(); });
	for (int32 Index = 0; Index < Events.Num(); ++Index)
	{
		// (Put back as it was after each: a handler may advance this instance again, and what
		// it was told of is still its event when that returns.)
		TGuardValue<FString> Told(EventSource, Sources[Index]);
		OnZuriEvent.Broadcast(FName(*Events[Index]));
	}
	for (const TPair<FName, FString>& Url : Asked)
	{
		// (Only the web's two schemes: a file is not let launch anything else.)
		if (bOpenUrls && World && World->IsGameWorld() && (Url.Value.StartsWith(TEXT("https://")) || Url.Value.StartsWith(TEXT("http://"))))
		{
			FPlatformProcess::LaunchURL(*Url.Value, nullptr, nullptr);
		}
		OnZuriUrl.Broadcast(Url.Key, Url.Value);
	}
	return bChanged;
}

void UZuriInstance::SetFit(EZuriFit InFit)
{
	bDirty |= Fit != InFit;
	Fit = InFit;
}

void UZuriInstance::SetAlignment(EZuriAlignment InAlignment)
{
	bDirty |= Alignment != InAlignment;
	Alignment = InAlignment;
}

bool UZuriInstance::Render(int32 Width, int32 Height)
{
	const FIntPoint Size(FMath::Min(Width, MaxRenderSize), FMath::Min(Height, MaxRenderSize));
	const bool bResized = Size != RenderSize;
	if (!Handle || Size.X <= 0 || Size.Y <= 0 || (!bDirty && !bResized))
	{
		return false;
	}

	// (Not tried where it cannot be, below SM5: the shaders are made for no less.)
	if (bDrawOnGpu && IsFeatureLevelSupported(GMaxRHIShaderPlatform, ERHIFeatureLevel::SM5))
	{
		// (sRGB, straight alpha and sampled as the CPU's texture is; a frame the GPU cannot draw,
		// the CPU's. Each texture made again by its own size: the two share RenderSize.)
		if (!Target || Target->SizeX != Size.X || Target->SizeY != Size.Y)
		{
			Target = NewObject<UTextureRenderTarget2D>(this);
			Target->AddressX = TA_Clamp;
			Target->AddressY = TA_Clamp;
			Target->Filter = TF_Bilinear;
			Target->LODGroup = TEXTUREGROUP_UI;
			Target->InitCustomFormat(Size.X, Size.Y, PF_R8G8B8A8, false);
			Target->UpdateResourceImmediate(false);
		}
		// (Its shader paints drawn on the GPU, as the frame saw them; one whose texture is made anew
		// the frame has in its own color: recorded again.)
		// (Its 3D Models too, within the GPU's textures, each into a texture of its own: on for
		// these records alone, a caller's Record has their pixels.)
		zuri_instance_set_models_drawn(Handle.Get(), uint32(GMaxTextureDimensions));
		TArray<uint8> Stream = Record(Size.X, Size.Y);
		if (DrawShaderPaints(true))
		{
			Stream = Record(Size.X, Size.Y);
		}
		DrawModels();
		zuri_instance_set_models_drawn(Handle.Get(), 0);
		TMap<uint32, TObjectPtr<UTextureRenderTarget2D>> Drawn = ShaderPaints;
		Drawn.Append(ModelTextures);
		bDrawnOnGpu = Zuri::DrawStream(MoveTemp(Stream), Target, FLinearColor::Transparent, true, Drawn);
		if (bDrawnOnGpu)
		{
			Pixels.Reset();
			RenderSize = Size;
			bDirty = false;
			return true;
		}
	}
	Pixels.SetNumUninitialized(Size.X * Size.Y * 4);
	if (!zuri_instance_render(Handle.Get(), Pixels.GetData(), static_cast<uint32>(Size.X), static_cast<uint32>(Size.Y), static_cast<uint32>(Fit) | static_cast<uint32>(Alignment) << 8, 0, false))
	{
		UE_LOG(LogZuri, Error, TEXT("Cannot render %s: %s"), *GetNameSafe(File), *Zuri::LastError());
		Pixels.Reset();
		RenderSize = FIntPoint::ZeroValue;
		return false;
	}
	RenderSize = Size;
	bDirty = false;
	// (Its shader paints, as the render saw them, read back: shown from the next Render on.)
	DrawShaderPaints(false);

	// (Of another size where the GPU drew the frames before: a frame it could not draw is the CPU's.)
	if (bResized || !Texture || Texture->GetSizeX() != Size.X || Texture->GetSizeY() != Size.Y)
	{
		// ponytail: a new texture per size change. Reuse a larger one if resizing every frame shows up in a profile.
		Texture = UTexture2D::CreateTransient(Size.X, Size.Y, PF_R8G8B8A8);
		Texture->SRGB = true;
		Texture->Filter = TF_Bilinear;
		Texture->AddressX = TA_Clamp;
		Texture->AddressY = TA_Clamp;
		Texture->LODGroup = TEXTUREGROUP_UI;
		Texture->NeverStream = true;

		FByteBulkData& Mip = Texture->GetPlatformData()->Mips[0].BulkData;
		FMemory::Memcpy(Mip.Lock(LOCK_READ_WRITE), Pixels.GetData(), Pixels.Num());
		Mip.Unlock();
		Texture->UpdateResource();
	}
	else
	{
		// The render thread reads the pixels later, so it gets its own copy, released once the upload is done.
		// ponytail: one copy per frame the CPU draws; SetDrawOnGpu draws on the GPU, without it.
		struct FFrame
		{
			FUpdateTextureRegion2D Region;
			TArray<uint8> Pixels;
		};
		const TSharedRef<FFrame> Frame = MakeShared<FFrame>(FFrame{ FUpdateTextureRegion2D(0, 0, 0, 0, Size.X, Size.Y), Pixels });
		Texture->UpdateTextureRegions(0, 1, &Frame->Region, static_cast<uint32>(Size.X) * 4, 4, Frame->Pixels.GetData(),
			[Frame](uint8*, const FUpdateTextureRegion2D*) { Frame->Pixels.Empty(); });
	}
	return true;
}

UTexture* UZuriInstance::GetShownTexture() const
{
	return bDrawnOnGpu ? static_cast<UTexture*>(Target) : static_cast<UTexture*>(Texture);
}

void UZuriInstance::SetDrawOnGpu(bool bOnGpu)
{
	if (bOnGpu != bDrawOnGpu)
	{
		bDrawOnGpu = bOnGpu;
		bDrawnOnGpu = false;
		// (The next Render draws whatever the size: the other texture holds no frame yet.)
		RenderSize = FIntPoint::ZeroValue;
	}
}

TArray<uint8> UZuriInstance::Record(int32 Width, int32 Height) const
{
	if (!Handle)
	{
		UE_LOG(LogZuri, Error, TEXT("Cannot record %s: it has no instance"), *GetNameSafe(File));
		return {};
	}
	size_t Length = 0;
	const uint8* Bytes = Handle ? zuri_instance_record(Handle.Get(), static_cast<uint32>(FMath::Max(Width, 0)), static_cast<uint32>(FMath::Max(Height, 0)),
		static_cast<uint32>(Fit) | static_cast<uint32>(Alignment) << 8, &Length) : nullptr;
	if (!Bytes)
	{
		UE_LOG(LogZuri, Error, TEXT("Cannot record %s: %s"), *GetNameSafe(File), *Zuri::LastError());
		return {};
	}
	return TArray<uint8>(Bytes, static_cast<int32>(Length));
}

TArray<FZuriProperty> UZuriInstance::GetProperties() const
{
	return GetPropertiesIn(FString());
}

TArray<FZuriProperty> UZuriInstance::GetPropertiesIn(const FString& Artboard) const
{
	const FTCHARToUTF8 Utf8Artboard(*Artboard);
	const uint32 Count = zuri_instance_property_count(Handle.Get(), Utf8Artboard.Get(), Utf8Artboard.Length());

	TArray<FZuriProperty> Properties;
	Properties.Reserve(Count);
	for (uint32 Index = 0; Index < Count; ++Index)
	{
		const FString Name = Zuri::ReadString([&](char* Buffer, size_t Capacity)
		{
			return zuri_instance_property_name(Handle.Get(), Utf8Artboard.Get(), Utf8Artboard.Length(), Index, Buffer, Capacity);
		});
		const FTCHARToUTF8 Utf8Path(*(Artboard.IsEmpty() ? Name : Artboard + TEXT("/") + Name));
		// (Its type by its place in the list: the file's to say, so also for a list with no copy yet.)
		FZuriProperty& Property = Properties.Add_GetRef({ Name, static_cast<EZuriPropertyType>(zuri_instance_property_type(Handle.Get(), Utf8Artboard.Get(), Utf8Artboard.Length(), Index)) });
		// Only an enum has options.
		const uint32 OptionCount = zuri_instance_property_option_count(Handle.Get(), Utf8Path.Get(), Utf8Path.Length());
		for (uint32 Option = 0; Option < OptionCount; ++Option)
		{
			Property.Options.Add(Zuri::ReadString([&](char* Buffer, size_t Capacity)
			{
				return zuri_instance_property_option_name(Handle.Get(), Utf8Path.Get(), Utf8Path.Length(), Option, Buffer, Capacity);
			}));
		}
	}
	return Properties;
}

bool UZuriInstance::HasProperty(const FString& Name) const
{
	const FTCHARToUTF8 Utf8Name(*Name);
	return zuri_instance_property_type_of(Handle.Get(), Utf8Name.Get(), Utf8Name.Length()) != ZURI_NONE;
}

bool UZuriInstance::WarnIfMissing(bool bFound, const TCHAR* Type, const FString& Name, bool bSetting) const
{
	if (!bFound)
	{
		// (A setter is also refused a nested property that the artboard around it binds into.)
		UE_LOG(LogZuri, Warning, TEXT("%s has no %s property called '%s'%s."), *GetNameSafe(File), Type, *Name,
			bSetting ? TEXT(" for the host to set (one that the artboard around it binds into is set through the outer property)") : TEXT(""));
	}
	return bFound;
}

bool UZuriInstance::SetNumber(const FString& Name, float Value)
{
	const FTCHARToUTF8 Utf8Name(*Name);
	return WarnIfMissing(zuri_instance_set_number(Handle.Get(), Utf8Name.Get(), Utf8Name.Length(), Value), TEXT("number"), Name, true);
}

float UZuriInstance::GetNumber(const FString& Name) const
{
	const FTCHARToUTF8 Utf8Name(*Name);
	float Value = 0.0f;
	zuri_instance_get_number(Handle.Get(), Utf8Name.Get(), Utf8Name.Length(), &Value);
	return Value;
}

bool UZuriInstance::SetBool(const FString& Name, bool bValue)
{
	// The runtime stores a bool as the number 0 or 1.
	return SetNumber(Name, bValue ? 1.0f : 0.0f);
}

bool UZuriInstance::GetBool(const FString& Name) const
{
	return GetNumber(Name) != 0.0f;
}

bool UZuriInstance::SetColor(const FString& Name, FLinearColor Color)
{
	return SetColor(Name, Color.ToFColorSRGB());
}

bool UZuriInstance::SetColor(const FString& Name, FColor Color)
{
	const FTCHARToUTF8 Utf8Name(*Name);
	return WarnIfMissing(zuri_instance_set_color(Handle.Get(), Utf8Name.Get(), Utf8Name.Length(), Color.ToPackedARGB()), TEXT("color"), Name, true);
}

FLinearColor UZuriInstance::GetColor(const FString& Name) const
{
	const FTCHARToUTF8 Utf8Name(*Name);
	uint32 Argb = 0;
	zuri_instance_get_color(Handle.Get(), Utf8Name.Get(), Utf8Name.Length(), &Argb);
	return FLinearColor::FromSRGBColor(FColor(Argb));
}

bool UZuriInstance::SetString(const FString& Name, const FString& Value)
{
	const FTCHARToUTF8 Utf8Name(*Name);
	const FTCHARToUTF8 Utf8Value(*Value);
	const bool bSet = zuri_instance_set_string(Handle.Get(), Utf8Name.Get(), Utf8Name.Length(), Utf8Value.Get(), Utf8Value.Length());
	if (!bSet)
	{
		UE_LOG(LogZuri, Warning, TEXT("%s has no string property called '%s' for the host to set, and no enum property of that name with an option '%s' (one that the artboard around it binds into is set through the outer property)."), *GetNameSafe(File), *Name, *Value);
	}
	return bSet;
}

FString UZuriInstance::GetString(const FString& Name) const
{
	const FTCHARToUTF8 Utf8Name(*Name);
	return Zuri::ReadString([this, &Utf8Name](char* Buffer, size_t Capacity)
	{
		return zuri_instance_get_string(Handle.Get(), Utf8Name.Get(), Utf8Name.Length(), Buffer, Capacity);
	});
}

bool UZuriInstance::FireTrigger(const FString& Name)
{
	const FTCHARToUTF8 Utf8Name(*Name);
	return WarnIfMissing(zuri_instance_fire(Handle.Get(), Utf8Name.Get(), Utf8Name.Length()), TEXT("trigger"), Name);
}

bool UZuriInstance::PointerEvent(uint32 Kind, FVector2D Position, int32 Pointer, int32 Button)
{
	return zuri_instance_pointer(Handle.Get(), Kind, static_cast<float>(Position.X), static_cast<float>(Position.Y), static_cast<uint32>(Pointer), static_cast<uint32>(Button));
}

bool UZuriInstance::PointerMove(FVector2D Position, int32 Pointer)
{
	return PointerEvent(ZURI_POINTER_MOVE, Position, Pointer);
}

bool UZuriInstance::PointerDown(FVector2D Position, int32 Pointer, int32 Button)
{
	return PointerEvent(ZURI_POINTER_DOWN, Position, Pointer, Button);
}

bool UZuriInstance::PointerUp(FVector2D Position, int32 Pointer, int32 Button)
{
	return PointerEvent(ZURI_POINTER_UP, Position, Pointer, Button);
}

bool UZuriInstance::PointerExit(int32 Pointer)
{
	return PointerEvent(ZURI_POINTER_EXIT, FVector2D::ZeroVector, Pointer);
}

void UZuriInstance::SetDragThreshold(float Distance)
{
	zuri_instance_set_drag_threshold(Handle.Get(), Distance);
}

bool UZuriInstance::Wheel(FVector2D Position, FVector2D Scroll)
{
	return zuri_instance_wheel(Handle.Get(), static_cast<float>(Position.X), static_cast<float>(Position.Y), static_cast<float>(Scroll.X), static_cast<float>(Scroll.Y));
}

bool UZuriInstance::Key(const FString& KeyName, bool bDown)
{
	// As for the pointer, the runtime notes the change and the next Advance reports it.
	const FTCHARToUTF8 Utf8Key(*KeyName);
	return zuri_instance_key(Handle.Get(), Utf8Key.Get(), Utf8Key.Length(), bDown);
}

bool UZuriInstance::EditKey(const FString& KeyName, int32 Modifiers, int32 System)
{
	const FTCHARToUTF8 Utf8Key(*KeyName);
	return zuri_instance_edit_key(Handle.Get(), Utf8Key.Get(), Utf8Key.Length(), static_cast<uint8_t>(Modifiers), static_cast<uint8_t>(System));
}

bool UZuriInstance::IsTyping() const
{
	return zuri_instance_typing(Handle.Get());
}

bool UZuriInstance::GetCaret(FVector2D& Position, float& Height)
{
	float X = 0.0f, Y = 0.0f;
	Height = 0.0f;
	const bool bFound = zuri_instance_caret(Handle.Get(), &X, &Y, &Height);
	Position = FVector2D(X, Y);
	return bFound;
}

bool UZuriInstance::TypeText(const FString& Text)
{
	const FTCHARToUTF8 Utf8Text(*Text);
	return zuri_instance_type_text(Handle.Get(), Utf8Text.Get(), Utf8Text.Length());
}

FString UZuriInstance::GetSelectedText()
{
	return Zuri::ReadString([this](char* Buffer, size_t Capacity) { return zuri_instance_selected_text(Handle.Get(), Buffer, Capacity); });
}

void UZuriInstance::GamepadConnected(int32 Id, bool bStandard, const TArray<float>& Buttons, const TArray<float>& Axes)
{
	zuri_instance_gamepad_connected(Handle.Get(), Id, bStandard, Buttons.GetData(), Buttons.Num(), Axes.GetData(), Axes.Num());
}

bool UZuriInstance::GamepadUpdate(int32 Id, const TArray<bool>& Axis, const TArray<int32>& Index, const TArray<float>& Value)
{
	if (Index.Num() != Axis.Num() || Value.Num() != Axis.Num())
	{
		return false;
	}
	return zuri_instance_gamepad_update(Handle.Get(), Id, Axis.GetData(), reinterpret_cast<const uint32*>(Index.GetData()), Value.GetData(), Axis.Num());
}

void UZuriInstance::GamepadDisconnected(int32 Id)
{
	zuri_instance_gamepad_disconnected(Handle.Get(), Id);
}

bool UZuriInstance::FocusNext(bool bBack)
{
	return zuri_instance_focus_next(Handle.Get(), bBack);
}

bool UZuriInstance::FocusToward(FVector2D Direction)
{
	return zuri_instance_focus_toward(Handle.Get(), static_cast<float>(Direction.X), static_cast<float>(Direction.Y));
}

bool UZuriInstance::Focus(const FString& Name)
{
	if (Name.IsEmpty())
	{
		return zuri_instance_focus(Handle.Get(), nullptr, 0);
	}
	const FTCHARToUTF8 Utf8Name(*Name);
	return zuri_instance_focus(Handle.Get(), Utf8Name.Get(), Utf8Name.Length());
}

FString UZuriInstance::GetFocused() const
{
	return Zuri::ReadString([this](char* Buffer, size_t Capacity) { return zuri_instance_focused(Handle.Get(), Buffer, Capacity); });
}
