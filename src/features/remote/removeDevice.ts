import { ipc, type RemoteAccountDevice } from "@/lib/ipc";
import { native } from "@/lib/native";
import { useOtherComputersStore } from "@/stores/otherComputers";
import { useRemoteStore } from "@/stores/remote";

/**
 * Sign a device out of the account, once the person said yes to what that stops. The devices
 * left, or `null` when they said no.
 */
export async function removeDevice(device: {
  id: string;
  name: string;
  computer?: boolean;
}): Promise<RemoteAccountDevice[] | null> {
  const stops = device.computer
    ? "It can no longer use your computers, and none of your devices can reach it. Agents running on it carry on."
    : "It can no longer use any of your computers.";
  const sure = await native.confirm(
    `${device.name} is signed out of your account. ${stops} It gets back in by signing in again.`,
    { title: `Remove ${device.name}?`, okLabel: "Remove" },
  );
  if (!sure) return null;
  const left = await ipc.remoteRemoveDevice(device.id);
  useRemoteStore.getState().known(device.id);
  void useOtherComputersStore.getState().load();
  return left;
}
