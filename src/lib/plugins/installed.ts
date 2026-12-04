import type {Plugin,PluginContext} from "./api";
import {invoke,extractError,isTauri} from "$lib/api/common";
import {convertFileSrc} from "@tauri-apps/api/core";
import {fileViewRegistry} from "./file-view-registry.svelte";
import {SVELTE_ABI} from "./svelte-abi";
/** SDK versions this host runs; must match SDK_VERSIONS in installed_plugins/package.rs. */
export const SUPPORTED_SDK_VERSIONS:readonly number[]=[1,2,3];

export interface InstalledPackage {
  digest:string;
  enabled:boolean;
  manifest:{id:string;name:string;description:string;version:string;sdkVersion:number;svelteVersion:string;frontend:string;styles:string;contributions:string[];services?:{id:string;major:number;methods:string[]}[];serviceDependencies?:{packageId:string;serviceId:string;major:number;optional?:boolean}[]};
}
export interface PackageRegistry {registerInstalled(plugins:Plugin[]):Promise<void>;removeInstalled(ids:readonly string[]):Promise<void>}
let current:InstalledPackage[]=[];
const loaded=new Map<string,InstalledPackage>();
const failures=new Map<string,string>();
const styles=new Map<string,HTMLLinkElement>();
let transition=Promise.resolve();

function serial(work:()=>Promise<void>):Promise<void>{const next=transition.catch(()=>{}).then(work);transition=next;return next;}
async function load(entry:InstalledPackage,registry:PackageRegistry,finishLoading:()=>void):Promise<void> {
  try {
    const {manifest}=entry;
    if(!SUPPORTED_SDK_VERSIONS.includes(manifest.sdkVersion)||manifest.svelteVersion!==SVELTE_ABI)throw new Error(`${manifest.name} requires a different plugin host`);
    (await import("./runtime-sdk")).exposePluginSDK();
    const base=`/${manifest.id}/${entry.digest}/`;
    const url=convertFileSrc(base+manifest.frontend,"plugin");
    const module=await import(/* @vite-ignore */ url) as {plugins?:Plugin[]};
    if(!Array.isArray(module.plugins)||new Set(module.plugins.map((plugin)=>plugin.id)).size!==module.plugins.length||module.plugins.length!==manifest.contributions.length||module.plugins.some((plugin)=>!manifest.contributions.includes(plugin.id)||typeof plugin.activate!=="function"))throw new Error("Plugin contributions differ from the installed manifest");
    const link=document.createElement("link");link.rel="stylesheet";link.href=convertFileSrc(base+manifest.styles,"plugin");
    await new Promise<void>((resolve,reject)=>{link.onload=()=>resolve();link.onerror=()=>reject(new Error(`Could not load ${manifest.name} styles`));document.head.append(link);});
    styles.set(manifest.id,link);
    const backend={invoke:<T>(method:string,params?:Record<string,unknown>)=>invoke<T>("plugin_backend_invoke",{packageId:manifest.id,method,params:params??{}})};
    try {
      // Activation acquires individual owner leases synchronously. Retire the
      // package lease now so a failed/disabled owner cannot be masked by siblings.
      finishLoading();
      await registry.registerInstalled(module.plugins.map((plugin)=>({...plugin,activate:(ctx:PluginContext)=>plugin.activate({...ctx,backend})})));
      loaded.set(manifest.id,entry);failures.delete(manifest.id);
    } catch(error) { link.remove();styles.delete(manifest.id);throw error; }
  } finally { finishLoading(); }
}

export function installedPackages():readonly InstalledPackage[]{return current;}
export async function refreshInstalledPackages(registry:PackageRegistry,discoveryComplete:()=>void=()=>{}):Promise<void>{
  return serial(async()=>{
    const pending=new Map<InstalledPackage,()=>void>();
    try {
      const next=await invoke<InstalledPackage[]>("list_installed_plugins");
      fileViewRegistry.discoverOwners(next.flatMap(entry=>entry.manifest.contributions));
      // A start failure describes an enabled install; drop it once that package is disabled or gone.
      for(const id of failures.keys())if(!next.some(entry=>entry.enabled&&entry.manifest.id===id))failures.delete(id);
      for(const entry of next)if(entry.enabled&&loaded.get(entry.manifest.id)?.digest!==entry.digest)
        pending.set(entry,fileViewRegistry.beginLoading(entry.manifest.contributions));
      discoveryComplete();
      for(const old of loaded.values())if(!next.some((entry)=>entry.manifest.id===old.manifest.id&&entry.enabled&&entry.digest===old.digest)){
        await registry.removeInstalled(old.manifest.contributions);styles.get(old.manifest.id)?.remove();styles.delete(old.manifest.id);loaded.delete(old.manifest.id);
      }
      for(const entry of next)if(entry.enabled&&!loaded.has(entry.manifest.id)){
        try { await load(entry,registry,pending.get(entry)!); } catch(error) { failures.set(entry.manifest.id,extractError(error)); }
      }
      current=next;
    } finally {
      discoveryComplete();
      for(const finish of pending.values())finish();
    }
  });
}

export async function installPackage(registry:PackageRegistry):Promise<void>{
  const path=await invoke<string|null>("pick_file",{options:{mode:"open",title:"Install plugin package",extensions:["teplugin"]}});
  if(!path)return;
  const entry=await invoke<InstalledPackage>("install_plugin",{path});
  await refreshInstalledPackages(registry);
  const failure=entry.enabled?packageFailure(entry.manifest.id):undefined;
  if(failure)throw new Error(`${entry.manifest.name} was installed but could not start: ${failure}`);
}
export async function uninstallPackage(id:string,registry:PackageRegistry):Promise<void>{
  await invoke("uninstall_plugin",{id});
  await refreshInstalledPackages(registry);
}
export const packageError=extractError;

export function packageFailure(id:string):string|undefined{return failures.get(id);}
export async function setPackageEnabled(id:string,enabled:boolean,registry:PackageRegistry):Promise<void>{
  await invoke("set_plugin_package_enabled",{id,enabled});await refreshInstalledPackages(registry);
}
let watching=false;
interface StartupInstallNotices {
  errors: string[];
  installed: Array<{ name: string; version: string }>;
}

async function reportStartupInstalls(): Promise<void> {
  try {
    const { errors, installed } = await invoke<StartupInstallNotices>("take_pending_plugin_install_notices");
    if (!errors.length && !installed.length) return;
    const { toastStore } = await import("$lib/state/toast.svelte");
    if (installed.length) {
      const packages = installed.map(({ name, version }) => `${name} ${version}`).join(", ");
      toastStore.show(`Installed ${packages}`, "success", { duration: 5000 });
    }
    if (errors.length) toastStore.error(errors.join("; "));
  } catch (error) {
    console.error("Could not read startup plugin installation notices", error);
  }
}
export async function watchInstalledPackages(registry:PackageRegistry):Promise<void>{
  if(!isTauri()||watching)return;watching=true;
  try {
    const [{ listen }, { getCurrentWindow }] = await Promise.all([
      import("@tauri-apps/api/event"),
      import("@tauri-apps/api/window"),
    ]);
    // Listen for both package broadcasts and the notice retry sent to this window on focus.
    await listen("plugins:changed", () => {
      void refreshInstalledPackages(registry).catch((error) => console.error("Could not refresh installed plugins", error));
      void reportStartupInstalls();
    }, { target: getCurrentWindow().label });
  }
  catch(error){watching=false;throw error;}
  await reportStartupInstalls();
}
