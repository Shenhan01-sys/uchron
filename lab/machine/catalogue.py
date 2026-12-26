"""Prints the store's catalogue as SQL: 1,200 things in 24 categories, with prices, and the pictures OpenCart comes with."""
import random

roll = random.Random(2026)
ROOMS = ["Desk", "Kitchen", "Garden", "Travel", "Workshop", "Studio", "Hallway", "Balcony"]
KINDS = {"Lamps": ["Lamp", "Lantern", "Reading Light"], "Bags": ["Bag", "Backpack", "Tote"], "Tools": ["Knife", "Brush", "Tape Measure"]}
LOOKS = ["Walnut", "Brass", "Linen", "Slate", "Copper", "Oak", "Canvas", "Enamel", "Cork", "Steel"]
MAKERS = ["Aalto", "Birch & Co", "Corvid", "Dune", "Elmwood", "Fjord", "Gable", "Harrow"]
PICTURES = ["canon_eos_5d_1.jpg", "hp_1.jpg", "apple_cinema_30.jpg", "compaq_presario.jpg", "htc_touch_hd_1.jpg", "imac_1.jpg",
            "iphone_1.jpg", "macbook_1.jpg", "nikon_d300_1.jpg", "palm_treo_pro_1.jpg", "samsung_tab_1.jpg", "sony_vaio_1.jpg"]


def rows(table, columns, values):
    for n in range(0, len(values), 200):
        print(f"INSERT INTO oc_{table} ({columns}) VALUES {','.join(values[n:n + 200])};")


def text(s):
    return "'" + s.replace("'", "''") + "'"


categories = [(1000 + i, f"{room} {kind}", kind) for i, (room, kind) in enumerate((r, k) for r in ROOMS for k in KINDS)]
rows("category", "category_id,image,parent_id,sort_order,status", [f"({c},'',0,{c},1)" for c, _, _ in categories])
rows("category_description", "category_id,language_id,name,description,meta_title,meta_description,meta_keyword",
     [f"({c},1,{text(name)},{text('Everything for the ' + name.split()[0].lower())},{text(name)},'','')" for c, name, _ in categories])
rows("category_path", "category_id,path_id,level", [f"({c},{c},0)" for c, _, _ in categories])
rows("category_to_store", "category_id,store_id", [f"({c},0)" for c, _, _ in categories])
things, about, places, shops = [], [], [], []
for n in range(1200):
    thing, (category, name, kind) = 10000 + n, categories[n % len(categories)]
    called = f"{roll.choice(LOOKS)} {name.split()[0]} {roll.choice(KINDS[kind])} by {roll.choice(MAKERS)} No. {n + 1}"
    price = roll.choice([12, 19, 24, 29, 39, 49, 79, 119, 189]) + roll.choice([0, 0.5, 0.9, 0.95])
    things.append(f"({thing},0,'LAB-{n:04d}','','','',100000,7,'catalog/demo/{roll.choice(PICTURES)}',0,1,{price},0,0,"
                  f"'2026-01-01',{roll.randint(1, 30) / 10},1,0,0,0,1,1,1,0,{n},1,'2026-01-01','2026-01-01')")
    about.append(f"({thing},1,{text(called)},{text(f'<p>{called}. Made to last, and to be repaired.</p>' * 3)},'',{text(called)},'','')")
    places.append(f"({thing},{category})")
    shops.append(f"({thing},0)")
print("SET SESSION sql_mode='';")
rows("product", "product_id,master_id,model,location,variant,override,quantity,stock_status_id,image,manufacturer_id,shipping,price,"
     "points,tax_class_id,date_available,weight,weight_class_id,length,width,height,length_class_id,subtract,minimum,rating,sort_order,"
     "status,date_added,date_modified", things)
rows("product_description", "product_id,language_id,name,description,tag,meta_title,meta_description,meta_keyword", about)
rows("product_to_category", "product_id,category_id", places)
rows("product_to_store", "product_id,store_id", shops)
print("UPDATE oc_setting SET value='' WHERE `key`='config_mail_engine';")
# OpenCart's own advice for more than a few hundred things: do not count them all again for every menu.
print("UPDATE oc_setting SET value='0' WHERE `key`='config_product_count';")
