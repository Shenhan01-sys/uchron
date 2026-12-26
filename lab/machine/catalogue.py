"""Prints the store's catalogue as SQL: 1,200 things in 24 categories, with prices and pictures, and a front page that shows them."""
import json
import random

roll = random.Random(2026)
ROOMS = ["Desk", "Kitchen", "Garden", "Travel", "Workshop", "Studio", "Hallway", "Balcony"]
KINDS = {"Lamps": ["Lamp", "Lantern", "Reading Light"], "Bags": ["Bag", "Backpack", "Tote"], "Tools": ["Knife", "Brush", "Tape Measure"]}
MAKERS = ["Aalto", "Birch & Co", "Corvid", "Dune", "Elmwood", "Fjord", "Gable", "Harrow"]


def rows(table, columns, values):
    for n in range(0, len(values), 200):
        print(f"INSERT INTO oc_{table} ({columns}) VALUES {','.join(values[n:n + 200])};")


def text(s):
    return "'" + s.replace("'", "''") + "'"


rooms = [(900 + i, room) for i, room in enumerate(ROOMS)]
categories = [(1000 + i, f"{room} {kind}", kind) for i, (room, kind) in enumerate((r, k) for r in ROOMS for k in KINDS)]
print("SET SESSION sql_mode='';\nUPDATE oc_category SET status=0;")
rows("category", "category_id,image,parent_id,sort_order,status",
     [f"({r},'',0,{r},1)" for r, _ in rooms] + [f"({c},'',{900 + i // len(KINDS)},{c},1)" for i, (c, _, _) in enumerate(categories)])
rows("category_description", "category_id,language_id,name,description,meta_title,meta_description,meta_keyword",
     [f"({c},1,{text(name)},{text('Everything for the ' + name.split()[0].lower())},{text(name)},'','')" for c, name in rooms + [c[:2] for c in categories]])
rows("category_path", "category_id,path_id,level", [f"({r},{r},0)" for r, _ in rooms] + [
    row for i, (c, _, _) in enumerate(categories) for row in (f"({c},{900 + i // len(KINDS)},0)", f"({c},{c},1)")])
rows("category_to_store", "category_id,store_id", [f"({c[0]},0)" for c in rooms + categories])
things, about, places, shops, shown = [], [], [], [], {}
for n in range(1200):
    thing, (category, name, kind) = 10000 + n, categories[n % len(categories)]
    what = roll.choice(KINDS[kind])
    called, picture = f"{name.split()[0]} {what} No. {n + 1} by {roll.choice(MAKERS)}", what.lower().replace(" ", "-")
    shown.setdefault(picture, thing)
    price = roll.choice([12, 19, 24, 29, 39, 49, 79, 119, 189]) + roll.choice([0, 0.5, 0.9, 0.95])
    things.append(f"({thing},0,'LAB-{n:04d}','','','',100000,7,'catalog/lab/{picture}-{n:04d}.webp',0,1,{price},0,0,"
                  f"'2026-01-01',{roll.randint(1, 30) / 10},1,0,0,0,1,1,1,0,{n},1,'2026-01-01','2026-01-01')")
    about.append(f"({thing},1,{text(called)},{text(f'<p>{called}. Made to last, and to be repaired.</p>' * 3)},'',{text(called)},'','')")
    places.append(f"({thing},{category})")
    shops.append(f"({thing},0)")
rows("product", "product_id,master_id,model,location,variant,override,quantity,stock_status_id,image,manufacturer_id,shipping,price,"
     "points,tax_class_id,date_available,weight,weight_class_id,length,width,height,length_class_id,subtract,minimum,rating,sort_order,"
     "status,date_added,date_modified", things)
rows("product_description", "product_id,language_id,name,description,tag,meta_title,meta_description,meta_keyword", about)
rows("product_to_category", "product_id,category_id", places)
rows("product_to_store", "product_id,store_id", shops)
print("UPDATE oc_setting SET value='' WHERE `key`='config_mail_engine';")
print("UPDATE oc_setting SET value='0' WHERE `key`='config_error_display';")
# OpenCart's own advice for more than a few hundred things: do not count them all again for every menu.
print("UPDATE oc_setting SET value='0' WHERE `key`='config_product_count';")
# The front page: a picture of the shelf, four of the things, and nothing of what OpenCart comes with.
featured = {"name": "Featured", "product_name": "", "product": [str(shown[p]) for p in ("lantern", "tote", "knife", "reading-light")],
            "axis": "horizontal", "limit": "4", "width": "200", "height": "200", "status": "1"}
print(f"UPDATE oc_module SET setting={text(json.dumps(featured))} WHERE module_id=2;")
print("DELETE FROM oc_banner_image; DELETE FROM oc_layout_module WHERE code IN ('opencart.banner.1', 'opencart.banner.4');")
rows("banner_image", "banner_id,language_id,title,link,image,sort_order", ["(7,1,'The shelf','','catalog/lab/shelf.webp',0)"])
print("UPDATE oc_setting SET value='Lab & Lantern' WHERE `key`='config_name'; UPDATE oc_setting SET value='' WHERE `key`='config_logo';")
