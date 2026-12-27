"""Prints the store's orders and prices as JSON, so that a test can look for what shoppers were promised."""
import json
import subprocess


def table(query):
    out = subprocess.run(["mariadb", "store", "--batch", "--raw", "--skip-column-names", "-e", query], capture_output=True, text=True, check=True)
    return [line.split("\t") for line in out.stdout.splitlines()]


print(json.dumps({
    "orders": table("SELECT o.order_id, o.email, o.order_status_id, o.total, GROUP_CONCAT(CONCAT(p.model, 'x', p.quantity, '@', p.price) ORDER BY p.model) "
                    "FROM oc_order o LEFT JOIN oc_order_product p USING (order_id) GROUP BY o.order_id"),
    "prices": table("SELECT model, price FROM oc_product WHERE model LIKE 'LAB-%'"),
}))
