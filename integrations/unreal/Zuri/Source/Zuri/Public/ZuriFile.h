#pragma once

#include "CoreMinimal.h"
#include "Templates/UniquePtr.h"
#include "UObject/Object.h"
#include "UObject/ObjectPtr.h"

#include "ZuriFile.generated.h"

class UAssetImportData;
class UMaterialInterface;
class USoundWave;
struct ZuriFile;

/** Releases a runtime file handle. */
struct FZuriFileDeleter
{
	ZURI_API void operator()(ZuriFile* Handle) const;
};

/** Which of a file's scripts may run (docs/dev/scripting.md, "Safety"). */
UENUM(BlueprintType)
enum class EZuriScripts : uint8
{
	/** None: a value a script would convert goes on as it is. */
	Off = 0,
	/** Those from source, as the file has them (the default). */
	Source = 1,
	/** Only those signed (zuri sign) by a key in TrustedScriptKeys. */
	Signed = 2,
};

/** A compiled Zuri scene (.zur): artboards with their animations, state machines and view models. */
UCLASS(BlueprintType)
class ZURI_API UZuriFile : public UObject
{
	GENERATED_BODY()

public:
	/**
	 * Replaces the contents with the bytes of a .zur file.
	 * @return false, leaving the asset as it was, if the runtime rejects the bytes.
	 */
	bool SetData(TArray<uint8> InData);

	/**
	 * The sounds the file carries, as the encoded files they were made from (WAV, say), by the id an
	 * event names its sound with. The importer makes Sounds of them.
	 */
	TMap<uint32, TArray<uint8>> GetEncodedSounds();

	/**
	 * The parsed file, loaded on first use and shared by every instance made from this asset.
	 * Null if the asset holds no valid data. Game thread only.
	 */
	ZuriFile* GetHandle();

	//~ Begin UObject
	virtual void BeginDestroy() override;
#if WITH_EDITOR
	virtual void PostEditChangeProperty(FPropertyChangedEvent& Event) override;
#endif
#if WITH_EDITORONLY_DATA
	virtual void PostInitProperties() override;
	virtual void GetAssetRegistryTags(FAssetRegistryTagsContext Context) const override;
#endif
	//~ End UObject

	/** Which of the file's scripts may run; for the instances made after. */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Scripts")
	void SetScripts(EZuriScripts InScripts);

	/**
	 * Trusts a public key (the 64 hex digits zuri keygen prints) whose signed scripts may run.
	 * @return false, trusting nothing, for anything but 64 hex digits.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Scripts")
	bool TrustScriptKey(const FString& Hex);

	/**
	 * How long one call of a script may run (ms), how long an instance's scripts may run in all
	 * in one frame (ms; 0 for no such limit), and how many megabytes all the file's instances'
	 * scripts may hold. @return false, changing nothing, for a call limit or a memory of 0.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Scripts")
	bool SetScriptLimits(int32 CallMs, int32 FrameMs, int32 MemoryMb);

	/** Which of the file's scripts may run. */
	UPROPERTY(EditAnywhere, BlueprintReadOnly, Category = "Zuri|Scripts")
	EZuriScripts Scripts = EZuriScripts::Source;

	/** How long one call of a script may run, in milliseconds. */
	UPROPERTY(EditAnywhere, BlueprintReadOnly, Category = "Zuri|Scripts", meta = (ClampMin = 1))
	int32 ScriptCallMs = 200;

	/** How long an instance's scripts may run in all in one frame, in milliseconds; 0 for no such limit. */
	UPROPERTY(EditAnywhere, BlueprintReadOnly, Category = "Zuri|Scripts", meta = (ClampMin = 0))
	int32 ScriptFrameMs = 0;

	/** How many megabytes all the file's instances' scripts may hold. */
	UPROPERTY(EditAnywhere, BlueprintReadOnly, Category = "Zuri|Scripts", meta = (ClampMin = 1))
	int32 ScriptMemoryMb = 64;

	/** Public keys (64 hex digits each, as zuri keygen prints them) whose signed scripts may run. */
	UPROPERTY(EditAnywhere, BlueprintReadOnly, Category = "Zuri|Scripts")
	TArray<FString> TrustedScriptKeys;

	/** Names of the artboards in the file, in file order. */
	UPROPERTY(VisibleAnywhere, BlueprintReadOnly, Category = "Zuri")
	TArray<FString> ArtboardNames;

	/**
	 * The file's sounds, by the id an event names its sound with: UZuriInstance plays them. They are made
	 * when the file is imported and kept inside this asset, so a file loaded any other way has none.
	 */
	UPROPERTY(VisibleAnywhere, Category = "Zuri")
	TMap<uint32, TObjectPtr<USoundWave>> Sounds;

	/**
	 * A material of each shader asset's HLSL, by its id (a shader request's asset): UZuriInstance
	 * draws the file's shader paints with them. Made when the file is imported (Unreal compiles no
	 * shader in a packaged game) and kept inside this asset; one the importer could not make is not
	 * here, and its paints show their own color.
	 */
	UPROPERTY(VisibleAnywhere, Category = "Zuri")
	TMap<uint32, TObjectPtr<UMaterialInterface>> ShaderMaterials;

	/** Each shader asset's HLSL (zuri build's, for the engines), by its id. */
	TMap<uint32, FString> GetShaderHlsl();

#if WITH_EDITORONLY_DATA
	/** Where the file was imported from, for reimporting. */
	UPROPERTY(VisibleAnywhere, Instanced, Category = "Import Settings")
	TObjectPtr<UAssetImportData> AssetImportData;
#endif

private:
	/** Gives the loaded file what Scripts and TrustedScriptKeys say. */
	void ApplyScripts();

	/** The .zur bytes. */
	UPROPERTY()
	TArray<uint8> Data;

	TUniquePtr<ZuriFile, FZuriFileDeleter> Handle;
};
