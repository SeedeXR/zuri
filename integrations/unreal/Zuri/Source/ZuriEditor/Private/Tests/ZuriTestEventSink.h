#pragma once

#include "CoreMinimal.h"
#include "UObject/Object.h"
#include "ZuriInstance.h"

#include "ZuriTestEventSink.generated.h"

class USoundWave;

/** Records the events and sounds an instance broadcasts, for the automation tests. */
UCLASS()
class UZuriTestEventSink : public UObject
{
	GENERATED_BODY()

public:
	UFUNCTION()
	void HandleZuriEvent(FName EventName)
	{
		Events.Add(EventName);
		if (From)
		{
			// (A handler may advance the instance again: what it was told of is still its event after that.)
			From->Advance(0.0f);
			Sources.Add(From->GetEventSource());
		}
	}

	UFUNCTION()
	void HandleZuriSound(USoundWave* Sound, float Volume) { Sounds.Emplace(Sound, Volume); }

	UFUNCTION()
	void HandleZuriUrl(FName EventName, const FString& Url) { Urls.Emplace(EventName, Url); }

	/** The instance to ask where each event came from, if that is wanted. */
	UPROPERTY()
	TObjectPtr<UZuriInstance> From;

	TArray<FName> Events;
	TArray<FString> Sources;
	TArray<TPair<FName, FString>> Urls;
	TArray<TPair<USoundWave*, float>> Sounds;
};
