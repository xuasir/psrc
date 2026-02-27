{
  "targets": [
    {
      "target_name": "chiaki_addon",
      "sources": ["src/chiaki_addon.cc"],
      "include_dirs": [
        "<!(node -p \"(function(){const f=require('fs');const p=require('path');const cwd=process.cwd();const c=[p.resolve(cwd,'../vendor/chiaki-ng/lib/include'),p.resolve(cwd,'../lib/include')];for(const d of c){try{if(f.statSync(d).isDirectory())return d;}catch{}}return c[0];})()\")"
      ],
      "libraries": ["<!(node scripts/resolve-chiaki-lib.cjs)"],
      "cflags_cc": ["-std=c++17"],
      "conditions": [
        [
          "OS==\"mac\"",
          {
            "xcode_settings": {
              "CLANG_CXX_LANGUAGE_STANDARD": "c++17",
              "OTHER_LDFLAGS": ["-Wl,-rpath,@loader_path"]
            },
            "copies": [
              {
                "files": ["<!(node scripts/resolve-chiaki-lib.cjs)"],
                "destination": "<(PRODUCT_DIR)"
              }
            ]
          }
        ],
        [
          "OS==\"linux\"",
          {
            "ldflags": ["-Wl,-rpath,\\$$ORIGIN"],
            "copies": [
              {
                "files": ["<!(node scripts/resolve-chiaki-lib.cjs)"],
                "destination": "<(PRODUCT_DIR)"
              }
            ]
          }
        ]
      ]
    }
  ]
}
