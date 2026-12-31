class Store:
    def __init__(self):
        self.items = [1, 2]
        self.d = {"a": [1]}
    def get(self): return self.items
    def total(self): return sum(self.items)
