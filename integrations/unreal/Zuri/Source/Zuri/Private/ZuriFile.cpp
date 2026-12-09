#include "ZuriFile.h"

#include "ImageCore.h"
#include "ImageUtils.h"
#include "Misc/Parse.h"
#include "Sound/SoundWave.h"
#include "ZuriRuntime.h"

#if WITH_EDITORONLY_DATA
#include "EditorFramework/AssetImportData.h"
#include "UObject/AssetRegistryTagsContext.h"
#endif

void FZuriFileDeleter::operator()(ZuriFile* Handle) const
{
	zuri_file_free(Handle);
}

/** Parses .zur bytes and gives the runtime the pixels of every embedded image, which the host decodes. */
static TUniquePtr<ZuriFile, FZuriFileDeleter> LoadFile(const TArray<uint8>& Data, const FString& Name)
{
	TUniquePtr<ZuriFile, FZuriFileDeleter> File(zuri_file_load(Data.GetData(), static_cast<size_t>(Data.Num())));
	if (!File)
	{
		UE_LOG(LogZuri, Error, TEXT("%s: %s"), *Name, *Zuri::LastError());
		return File;
	}

	const uint32 ImageCount = zuri_file_image_count(File.Get());
	for (uint32 Index = 0; Index < ImageCount; ++Index)
	{
		const uint32 Id = zuri_file_image_id(File.Get(), Index);
		size_t EncodedSize = 0;
		const uint8* Encoded = zuri_file_image_bytes(File.Get(), Id, &EncodedSize);

		FImage Image;
		if (!FImageUtils::DecompressImage(Encoded, static_cast<int64>(EncodedSize), Image))
		{
			UE_LOG(LogZuri, Warning, TEXT("%s: image %u is in a format Unreal cannot decode (WebP, for one) and will not be drawn."), *Name, Id);
			continue;
		}

		// The runtime takes straight-alpha RGBA8; FColor is BGRA in memory.
		Image.ChangeFormat(ERawImageFormat::BGRA8, EGammaSpace::sRGB);
		for (FColor& Pixel : Image.AsBGRA8())
		{
			Swap(Pixel.B, Pixel.R);
		}
		if (!zuri_file_set_image(File.Get(), Id, static_cast<uint32>(Image.SizeX), static_cast<uint32>(Image.SizeY), Image.RawData.GetData()))
		{
			UE_LOG(LogZuri, Warning, TEXT("%s: image %u: %s"), *Name, Id, *Zuri::LastError());
		}
	}
	return File;
}

bool UZuriFile::SetData(TArray<uint8> InData)
{
	TUniquePtr<ZuriFile, FZuriFileDeleter> NewHandle = LoadFile(InData, GetName());
	if (!NewHandle)
	{
		return false;
	}

	Data = MoveTemp(InData);
	Handle = MoveTemp(NewHandle);
	ApplyScripts();
	ArtboardNames = Zuri::ReadNames(Handle.Get(), zuri_file_artboard_count(Handle.Get()), zuri_file_artboard_name);
	// They were the old file's.
	Sounds.Reset();
	ShaderMaterials.Reset();
	return true;
}

/** The 32 bytes of a key given as 64 hex digits; false for anything else. */
static bool ParseScriptKey(const FString& Untrimmed, uint8 (&OutKey)[32])
{
	// (A key pasted with a space round it is that key.)
	const FString Hex = Untrimmed.TrimStartAndEnd();
	if (Hex.Len() != 64)
	{
		return false;
	}
	for (int32 Index = 0; Index < 32; ++Index)
	{
		const TCHAR High = Hex[Index * 2], Low = Hex[Index * 2 + 1];
		if (!FChar::IsHexDigit(High) || !FChar::IsHexDigit(Low))
		{
			return false;
		}
		OutKey[Index] = static_cast<uint8>(FParse::HexDigit(High) * 16 + FParse::HexDigit(Low));
	}
	return true;
}

void UZuriFile::ApplyScripts()
{
	if (!Handle)
	{
		return;
	}
	zuri_file_set_scripts(Handle.Get(), static_cast<uint32>(Scripts));
	zuri_file_set_script_limits(Handle.Get(), static_cast<uint32>(FMath::Max(ScriptCallMs, 1)), static_cast<uint32>(FMath::Max(ScriptFrameMs, 0)), static_cast<uint32>(FMath::Max(ScriptMemoryMb, 1)));
	for (const FString& Hex : TrustedScriptKeys)
	{
		uint8 Key[32];
		if (ParseScriptKey(Hex, Key))
		{
			zuri_file_trust_script_key(Handle.Get(), Key);
		}
		else
		{
			UE_LOG(LogZuri, Warning, TEXT("%s: a trusted script key is 64 hex digits, not '%s'."), *GetName(), *Hex);
		}
	}
}

#if WITH_EDITOR
void UZuriFile::PostEditChangeProperty(FPropertyChangedEvent& Event)
{
	Super::PostEditChangeProperty(Event);
	// What scripts may run was changed in the editor: the file is loaded again with it, as a
	// key cannot be taken back from a loaded one (an instance already made keeps its own).
	const FName Changed = Event.GetMemberPropertyName();
	if (Changed == GET_MEMBER_NAME_CHECKED(UZuriFile, Scripts) || Changed == GET_MEMBER_NAME_CHECKED(UZuriFile, TrustedScriptKeys) || Changed == GET_MEMBER_NAME_CHECKED(UZuriFile, ScriptCallMs)
		|| Changed == GET_MEMBER_NAME_CHECKED(UZuriFile, ScriptFrameMs) || Changed == GET_MEMBER_NAME_CHECKED(UZuriFile, ScriptMemoryMb))
	{
		Handle.Reset();
	}
}
#endif

bool UZuriFile::SetScriptLimits(int32 CallMs, int32 FrameMs, int32 MemoryMb)
{
	if (CallMs <= 0 || FrameMs < 0 || MemoryMb <= 0)
	{
		return false;
	}
	ScriptCallMs = CallMs;
	ScriptFrameMs = FrameMs;
	ScriptMemoryMb = MemoryMb;
	if (Handle)
	{
		zuri_file_set_script_limits(Handle.Get(), static_cast<uint32>(CallMs), static_cast<uint32>(FrameMs), static_cast<uint32>(MemoryMb));
	}
	return true;
}

void UZuriFile::SetScripts(EZuriScripts InScripts)
{
	Scripts = InScripts;
	if (Handle)
	{
		zuri_file_set_scripts(Handle.Get(), static_cast<uint32>(Scripts));
	}
}

bool UZuriFile::TrustScriptKey(const FString& Hex)
{
	uint8 Key[32];
	if (!ParseScriptKey(Hex, Key))
	{
		return false;
	}
	TrustedScriptKeys.AddUnique(Hex.TrimStartAndEnd());
	if (Handle)
	{
		zuri_file_trust_script_key(Handle.Get(), Key);
	}
	return true;
}

TMap<uint32, TArray<uint8>> UZuriFile::GetEncodedSounds()
{
	TMap<uint32, TArray<uint8>> Encoded;
	const ZuriFile* Loaded = GetHandle();
	for (uint32 Index = 0, Count = Loaded ? zuri_file_sound_count(Loaded) : 0; Index < Count; ++Index)
	{
		const uint32 Id = zuri_file_sound_id(Loaded, Index);
		size_t Length = 0;
		const uint8* Bytes = zuri_file_sound_bytes(Loaded, Id, &Length);
		Encoded.Add(Id, TArray<uint8>(Bytes, static_cast<int32>(Length)));
	}
	return Encoded;
}

TMap<uint32, FString> UZuriFile::GetShaderHlsl()
{
	TMap<uint32, FString> Hlsl;
	const ZuriFile* Loaded = GetHandle();
	for (uint32 Index = 0, Count = Loaded ? zuri_file_shader_count(Loaded) : 0; Index < Count; ++Index)
	{
		const uint32 Id = zuri_file_shader_id(Loaded, Index);
		Hlsl.Add(Id, Zuri::ReadString([&](char* Buffer, size_t Capacity) { return zuri_file_shader_source(Loaded, Id, 2, Buffer, Capacity); }));
	}
	return Hlsl;
}

ZuriFile* UZuriFile::GetHandle()
{
	if (!Handle && !Data.IsEmpty())
	{
		Handle = LoadFile(Data, GetName());
		ApplyScripts();
	}
	return Handle.Get();
}

void UZuriFile::BeginDestroy()
{
	// Here rather than in the destructor, which may run off the game thread.
	Handle.Reset();
	Super::BeginDestroy();
}

#if WITH_EDITORONLY_DATA
void UZuriFile::PostInitProperties()
{
	if (!HasAnyFlags(RF_ClassDefaultObject))
	{
		AssetImportData = NewObject<UAssetImportData>(this, TEXT("AssetImportData"));
	}
	Super::PostInitProperties();
}

void UZuriFile::GetAssetRegistryTags(FAssetRegistryTagsContext Context) const
{
	if (AssetImportData)
	{
		Context.AddTag(FAssetRegistryTag(SourceFileTagName(), AssetImportData->GetSourceData().ToJson(), FAssetRegistryTag::TT_Hidden));
	}
	Super::GetAssetRegistryTags(Context);
}
#endif
