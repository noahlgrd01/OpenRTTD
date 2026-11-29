/* This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md. */
class ObjTest extends GSInfo {
	function GetAuthor()      { return "OpenRTTD"; }
	function GetName()        { return "ObjTest"; }
	function GetShortName()   { return "OBJT"; }
	function GetDescription() { return "Creates, changes and removes signs, goals, story pages and league tables at random, for comparing builds."; }
	function GetVersion()     { return 1; }
	function GetAPIVersion()  { return "17"; }
	function GetDate()        { return "2026-11-29"; }
	function CreateInstance() { return "ObjTest"; }
	function UseAsRandomAI()  { return false; }
}
RegisterGS(ObjTest());
