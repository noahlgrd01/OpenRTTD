/* This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md. */
class TestAI extends AIInfo {
	function GetAuthor()      { return "OpenRTTD"; }
	function GetName()        { return "TestAI"; }
	function GetShortName()   { return "TSTA"; }
	function GetDescription() { return "Deterministic AI building bus lines in towns and an air route, to compare builds with vehicles running."; }
	function GetVersion()     { return 1; }
	function GetAPIVersion()  { return "17"; }
	function GetDate()        { return "2026-11-29"; }
	function CreateInstance() { return "TestAI"; }
	function UseAsRandomAI()  { return true; }
}
RegisterAI(TestAI());
