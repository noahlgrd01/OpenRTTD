/* This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md.
 * Exercises the pools of signs, goals, story pages and elements, league tables and elements: objects are
 * created, changed and removed at random, and every resulting id is printed. */
class ObjTest extends GSController {
	signs = null; goals = null; pages = null; elements = null; tables = null; rows = null; element_page = null;
	constructor() { signs = []; goals = []; pages = []; elements = []; tables = []; rows = []; element_page = {}; }
}

function ObjTest::Pick(list) { return list[GSBase.RandRange(list.len())]; }

function ObjTest::Remove(list, id)
{
	foreach (i, v in list) if (v == id) { list.remove(i); return; }
}

function ObjTest::Step(n)
{
	local tile = GSMap.GetTileIndex(10 + GSBase.RandRange(40), 10 + GSBase.RandRange(40));
	switch (GSBase.RandRange(12)) {
		case 0: case 1: {
			local id = GSSign.BuildSign(tile, "sign " + n);
			if (GSSign.IsValidSign(id)) signs.append(id);
			print("sign new " + id);
			break;
		}
		case 2:
			if (signs.len() > 0) { local id = Pick(signs); print("sign del " + id + " " + GSSign.RemoveSign(id)); Remove(signs, id); }
			break;
		case 3: {
			local id = GSGoal.New(GSCompany.COMPANY_INVALID, "goal " + n, GSGoal.GT_TILE, tile);
			if (GSGoal.IsValidGoal(id)) goals.append(id);
			print("goal new " + id);
			break;
		}
		case 4:
			if (goals.len() > 0) {
				local id = Pick(goals);
				if (GSBase.Chance(1, 2)) { print("goal text " + id + " " + GSGoal.SetText(id, "changed " + n) + " " + GSGoal.SetCompleted(id, true)); }
				else { print("goal del " + id + " " + GSGoal.Remove(id)); Remove(goals, id); }
			}
			break;
		case 5: {
			local id = GSStoryPage.New(GSCompany.COMPANY_INVALID, "page " + n);
			if (GSStoryPage.IsValidStoryPage(id)) pages.append(id);
			print("page new " + id);
			break;
		}
		case 6:
			if (pages.len() > 0) {
				local p = Pick(pages);
				local e = GSStoryPage.NewElement(p, GSStoryPage.SPET_TEXT, 0, "text " + n);
				if (GSStoryPage.IsValidStoryPageElement(e)) { elements.append(e); element_page[e] <- p; }
				print("element new " + e + " on " + p);
			}
			break;
		case 7:
			if (elements.len() > 0) {
				local e = Pick(elements);
				if (GSBase.Chance(1, 2)) print("element update " + e + " " + GSStoryPage.UpdateElement(e, 0, "updated " + n));
				else { print("element del " + e + " " + GSStoryPage.RemoveElement(e)); Remove(elements, e); }
			}
			break;
		case 8:
			if (pages.len() > 0) {
				local p = Pick(pages);
				/* Removing a page removes its elements. */
				foreach (e in clone elements) if (element_page[e] == p) Remove(elements, e);
				print("page del " + p + " " + GSStoryPage.Remove(p));
				Remove(pages, p);
			}
			break;
		case 9: {
			local id = GSLeagueTable.New("table " + n, "header", "footer");
			if (GSLeagueTable.IsValidLeagueTable(id)) tables.append(id);
			print("table new " + id);
			break;
		}
		case 10:
			if (tables.len() > 0) {
				local t = Pick(tables);
				local r = GSLeagueTable.NewElement(t, GSBase.RandRange(1000), GSCompany.COMPANY_INVALID, "row " + n, "" + n, GSLeagueTable.LINK_TILE, tile);
				if (GSLeagueTable.IsValidLeagueTableElement(r)) rows.append(r);
				print("row new " + r + " in " + t);
			}
			break;
		case 11:
			if (rows.len() > 0) {
				local r = Pick(rows);
				if (GSBase.Chance(1, 2)) print("row score " + r + " " + GSLeagueTable.UpdateElementScore(r, GSBase.RandRange(1000), "s" + n));
				else { print("row del " + r + " " + GSLeagueTable.RemoveElement(r)); Remove(rows, r); }
			}
			break;
	}
}

function ObjTest::Start()
{
	for (local n = 0; n < 600; n++) {
		this.Step(n);
		if (n % 50 == 0) this.Sleep(1);
	}
	print("counts " + signs.len() + " " + goals.len() + " " + pages.len() + " " + elements.len() + " " + tables.len() + " " + rows.len());
	print("done");
	while (true) this.Sleep(100);
}
